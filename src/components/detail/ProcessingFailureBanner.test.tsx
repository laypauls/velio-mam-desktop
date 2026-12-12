// Categories: Happy (T-ui-jobretry-08) / Boundary (T-ui-jobretry-09) / External (T-ui-jobretry-08b)
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { render, screen, waitFor } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { toast } from "sonner"
import { afterEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { ApiProvider } from "@/lib/api"
import { createMockApi } from "@/lib/api/mock"
import type { AssetDetail, ProcessingFailure } from "@/lib/ipc-contract"
import { StatusBanner } from "./StatusBanner"

vi.mock("sonner", () => ({ toast: { error: vi.fn(), success: vi.fn(), info: vi.fn() } }))

afterEach(() => vi.clearAllMocks())

async function setup(patch: Partial<AssetDetail>) {
  const api = createMockApi({ count: 10 })
  const base = await api.getAssetDetail(1)
  const detail: AssetDetail = { ...base, ...patch }
  const retry = vi.spyOn(api, "processingRetryAsset").mockResolvedValue({ meta: false, thumb: true, hash: false })
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  render(
    <QueryClientProvider client={queryClient}>
      <ApiProvider api={api}>
        <StatusBanner detail={detail} />
      </ApiProvider>
    </QueryClientProvider>
  )
  return { retry, detail, user: userEvent.setup() }
}

const thumbCorrupt: ProcessingFailure = { kind: "thumb", code: "corrupt" }

describe("StatusBanner processing failures", () => {
  it("T-ui-jobretry-08 [Happy] shows the title and reason and retries the asset via processingRetryAsset(id)", async () => {
    // Arrange
    const { retry, detail, user } = await setup({ processingFailures: [thumbCorrupt, { kind: "meta", code: "timeout" }] })
    // Assert
    expect(screen.getByText("썸네일을 만들지 못했습니다")).toBeTruthy()
    expect(screen.getByText("사유: 파일이 손상되었거나 지원하지 않는 형식입니다")).toBeTruthy()
    expect(screen.getByText("메타데이터를 읽지 못했습니다")).toBeTruthy()
    expect(screen.getByText("사유: 처리 시간이 초과되었습니다")).toBeTruthy()
    // Act
    await user.click(screen.getByRole("button", { name: "다시 시도" }))
    // Assert
    expect(retry).toHaveBeenCalledWith(detail.assetId)
    await waitFor(() => expect(toast.success).toHaveBeenCalledWith("다시 처리하도록 대기열에 올렸습니다."))
  })

  it("T-ui-jobretry-08b [External] a rejected retry surfaces an error toast", async () => {
    const { retry, user } = await setup({ processingFailures: [thumbCorrupt] })
    retry.mockRejectedValueOnce({ code: "offline", message: "offline" })
    await user.click(screen.getByRole("button", { name: "다시 시도" }))
    await waitFor(() => expect(toast.error).toHaveBeenCalledTimes(1))
  })

  it("T-ui-jobretry-09 [Boundary] no retry button when offline or superseded; renders nothing when there are no failures", async () => {
    // Arrange / Act
    const offline = await setup({ processingFailures: [thumbCorrupt], availability: "offline" })
    // Assert: 사유는 보이되 버튼은 없다
    expect(screen.getByText("썸네일을 만들지 못했습니다")).toBeTruthy()
    expect(screen.queryByRole("button", { name: "다시 시도" })).toBeNull()
    expect(offline.retry).not.toHaveBeenCalled()
  })

  it("T-ui-jobretry-09b [Boundary] superseded assets cannot retry", async () => {
    await setup({ processingFailures: [thumbCorrupt], status: "superseded" })
    expect(screen.queryByRole("button", { name: "다시 시도" })).toBeNull()
  })

  it("T-ui-jobretry-09c [Boundary] an unknown code falls back to the generic reason", async () => {
    await setup({ processingFailures: [{ kind: "hash", code: "brand_new" as ProcessingFailure["code"] }] })
    expect(screen.getByText("중복 검사를 하지 못했습니다")).toBeTruthy()
    expect(screen.getByText("사유: 알 수 없는 오류로 처리하지 못했습니다")).toBeTruthy()
  })

  it("T-ui-jobretry-09d [Boundary] no failures renders no processing banner", async () => {
    await setup({ processingFailures: [] })
    expect(screen.queryByText(/만들지 못했습니다|읽지 못했습니다/)).toBeNull()
    expect(screen.queryByRole("button", { name: "다시 시도" })).toBeNull()
  })
})
