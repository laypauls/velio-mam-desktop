// Categories: Happy (T-ui-jobretry-01) / Boundary (T-ui-jobretry-02) / Business rule (T-ui-jobretry-03, 06) / External (T-ui-jobretry-04) / Concurrency (T-ui-jobretry-05)
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { render, screen, waitFor, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { toast } from "sonner"
import { afterEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { ApiProvider } from "@/lib/api"
import { createMockApi } from "@/lib/api/mock"
import type { JobCounts, JobKind, JobSummary, RetryFailedResult } from "@/lib/ipc-contract"
import { StatusBar } from "./StatusBar"

vi.mock("sonner", () => ({ toast: { error: vi.fn(), success: vi.fn(), info: vi.fn() } }))

afterEach(() => vi.clearAllMocks())

const ZERO: JobCounts = { pending: 0, running: 0, failed: 0 }
const KINDS: JobKind[] = ["scan", "meta", "thumb", "hash", "index", "ai", "scene", "plugin"]

function summary(retryable: JobSummary["retryable"] = {}, extra: Partial<JobSummary> = {}): JobSummary {
  return {
    paused: false,
    pausedKinds: [],
    counts: Object.fromEntries(KINDS.map((k) => [k, ZERO])) as Record<JobKind, JobCounts>,
    scan: null,
    totalAssets: 0,
    scanErrors: 0,
    retryable,
    ...extra,
  }
}

function setup(initial: JobSummary) {
  const api = createMockApi({ count: 10 })
  vi.spyOn(api, "jobSummary").mockResolvedValue(initial)
  vi.spyOn(api, "onJobsProgress").mockResolvedValue(() => {})
  const retry = vi.spyOn(api, "jobsRetryFailed")
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  render(
    <QueryClientProvider client={queryClient}>
      <ApiProvider api={api}>
        <StatusBar />
      </ApiProvider>
    </QueryClientProvider>
  )
  return { retry, user: userEvent.setup() }
}

async function openPopover(user: ReturnType<typeof userEvent.setup>) {
  await user.click(await screen.findByRole("button", { name: /백그라운드 작업/ }))
  return screen.findByRole("table")
}

const result = (reset: RetryFailedResult["reset"], s: JobSummary): RetryFailedResult => ({ reset, summary: s })

describe("JobQueuePopover failed-job retry", () => {
  it("T-ui-jobretry-01 [Happy] a failed thumb row retries via jobsRetryFailed(\"thumb\") and the table takes the returned summary", async () => {
    // Arrange
    const { retry, user } = setup(summary({ thumb: 4 }))
    retry.mockResolvedValue(result({ thumb: 4 }, summary({})))
    const table = await openPopover(user)
    const row = within(table).getByRole("rowheader", { name: "썸네일" }).closest("tr")!
    expect(within(row).getAllByRole("cell")[2].textContent).toBe("4")
    // Act
    await user.click(within(row).getByRole("button", { name: "썸네일 실패 재시도" }))
    // Assert
    expect(retry).toHaveBeenCalledWith("thumb")
    await waitFor(() => expect(within(row).getAllByRole("cell")[2].textContent).toBe("0"))
    expect(within(row).queryByRole("button", { name: "썸네일 실패 재시도" })).toBeNull()
    expect(toast.success).toHaveBeenCalledTimes(1)
  })

  it("T-ui-jobretry-02 [Boundary] no retry buttons when nothing is retryable; with failures the footer button retries everything (null)", async () => {
    // Arrange
    const none = setup(summary())
    const table = await openPopover(none.user)
    // Assert: 0 건
    expect(within(table).queryByRole("button", { name: /실패 재시도/ })).toBeNull()
    expect(screen.queryByRole("button", { name: /실패 모두 재시도/ })).toBeNull()
  })

  it("T-ui-jobretry-02b [Happy] Σ retryable > 0 shows \"실패 모두 재시도 N\" which calls jobsRetryFailed(null)", async () => {
    const { retry, user } = setup(summary({ thumb: 4, meta: 1, index: 27 }))
    retry.mockResolvedValue(result({ meta: 1, thumb: 4, index: 27 }, summary({})))
    await openPopover(user)
    await user.click(screen.getByRole("button", { name: "실패 모두 재시도 32" }))
    expect(retry).toHaveBeenCalledWith(null)
    expect(toast.success).toHaveBeenCalledWith("실패한 작업 32건을 다시 대기열에 올렸습니다.")
  })

  it("T-ui-jobretry-03 [Business rule] the search index row only appears when retryable.index > 0 and has no pause button", async () => {
    // Arrange
    const { user } = setup(summary({ index: 27 }))
    // Act
    const table = await openPopover(user)
    // Assert
    const row = within(table).getByRole("rowheader", { name: "검색 색인" }).closest("tr")!
    expect(within(row).getAllByRole("cell")[2].textContent).toBe("27")
    expect(within(row).getByRole("button", { name: "검색 색인 실패 재시도" })).toBeTruthy()
    expect(within(row).queryByRole("button", { name: /일시정지|재개/ })).toBeNull()
  })

  it("T-ui-jobretry-03b [Boundary] no search index row when retryable.index is absent", async () => {
    const { user } = setup(summary({ thumb: 1 }))
    const table = await openPopover(user)
    expect(within(table).queryByRole("rowheader", { name: "검색 색인" })).toBeNull()
  })

  it("T-ui-jobretry-04 [External] a rejected retry surfaces an error toast and keeps the table", async () => {
    const { retry, user } = setup(summary({ thumb: 4 }))
    retry.mockRejectedValue({ code: "internal", message: "boom" })
    await openPopover(user)
    await user.click(screen.getByRole("button", { name: "썸네일 실패 재시도" }))
    await waitFor(() => expect(toast.error).toHaveBeenCalledTimes(1))
    expect(screen.getByRole("button", { name: "썸네일 실패 재시도" })).toBeTruthy()
  })

  it("T-ui-jobretry-05 [Concurrency] buttons are disabled while a retry is in flight so a second click does not call again", async () => {
    // Arrange
    const { retry, user } = setup(summary({ thumb: 4, meta: 1 }))
    let release: (r: RetryFailedResult) => void = () => {}
    retry.mockReturnValue(new Promise<RetryFailedResult>((resolve) => (release = resolve)))
    await openPopover(user)
    // Act
    await user.click(screen.getByRole("button", { name: "썸네일 실패 재시도" }))
    await user.click(screen.getByRole("button", { name: "썸네일 실패 재시도" }))
    // Assert
    expect(retry).toHaveBeenCalledTimes(1)
    expect((screen.getByRole("button", { name: "메타데이터 실패 재시도" }) as HTMLButtonElement).disabled).toBe(true)
    expect((screen.getByRole("button", { name: /실패 모두 재시도/ }) as HTMLButtonElement).disabled).toBe(true)
    release(result({ thumb: 4 }, summary({})))
    await waitFor(() => expect(toast.success).toHaveBeenCalledTimes(1))
  })

  it("T-ui-jobretry-06 [Business rule] retrying while paused adds the \"재개하면 처리됩니다\" hint; zero reset shows the none message", async () => {
    // Arrange
    const paused = summary({ thumb: 4 }, { paused: true })
    const { retry, user } = setup(paused)
    retry.mockResolvedValueOnce(result({ thumb: 4 }, summary({}, { paused: true })))
    await openPopover(user)
    // Act
    await user.click(screen.getByRole("button", { name: "썸네일 실패 재시도" }))
    // Assert
    await waitFor(() => expect(toast.info).toHaveBeenCalledWith("작업이 일시정지되어 있습니다. 재개하면 처리됩니다."))
  })

  it("T-ui-jobretry-06b [Boundary] reset total 0 shows only the \"no failed items\" message", async () => {
    const { retry, user } = setup(summary({ thumb: 4 }, { paused: true }))
    retry.mockResolvedValueOnce(result({ thumb: 0 }, summary({}, { paused: true })))
    await openPopover(user)
    await user.click(screen.getByRole("button", { name: "썸네일 실패 재시도" }))
    await waitFor(() => expect(toast.info).toHaveBeenCalledTimes(1))
    expect(toast.info).toHaveBeenCalledWith("다시 시도할 실패 작업이 없습니다.")
    expect(toast.success).not.toHaveBeenCalled()
  })

  it("T-ui-jobretry-11 [Business rule] the empty text shows only when there is neither active work nor a retryable failure", async () => {
    // Arrange: 대기·실행 작업 없음 + 재시도 가능한 실패 있음
    const failed = setup(summary({ thumb: 4 }))
    await openPopover(failed.user)
    // Assert
    expect(screen.queryByText("대기 중인 작업이 없습니다.")).toBeNull()
  })

  it("T-ui-jobretry-11b [Boundary] the empty text shows when nothing is active and nothing is retryable", async () => {
    const idle = setup(summary())
    await openPopover(idle.user)
    expect(screen.getByText("대기 중인 작업이 없습니다.")).toBeTruthy()
  })
})
