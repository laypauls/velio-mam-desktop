// Categories: Happy (T-ui-dismiss-01/02/03/04) / Boundary (T-ui-dismiss-01/05) / External (T-ui-dismiss-02b) / Business rule (T-ui-dismiss-02c/05)
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { render, screen, waitFor, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { toast } from "sonner"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { ApiProvider } from "@/lib/api"
import { createMockApi } from "@/lib/api/mock"
import type { CommandError, FailedJobRow, FailedListPage, JobCounts, JobKind, JobSummary } from "@/lib/ipc-contract"
import { stubLayout } from "@/test/layout"
import { useSelectionStore } from "@/stores"
import { StatusBar } from "./StatusBar"

vi.mock("sonner", () => ({ toast: { error: vi.fn(), success: vi.fn(), info: vi.fn() } }))

beforeEach(() => stubLayout())

afterEach(() => {
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
  vi.clearAllMocks()
  useSelectionStore.setState({ ids: new Set(), anchor: null, activeId: null })
})

const ZERO: JobCounts = { pending: 0, running: 0, failed: 0 }
const KINDS: JobKind[] = ["scan", "meta", "thumb", "hash", "index", "ai", "scene", "plugin"]

function summary(retryable: JobSummary["retryable"], pending: Partial<Record<JobKind, number>> = {}): JobSummary {
  const counts = Object.fromEntries(KINDS.map((k) => [k, { ...ZERO, pending: pending[k] ?? 0 }])) as Record<JobKind, JobCounts>
  return { paused: false, pausedKinds: [], counts, scan: null, totalAssets: 0, scanErrors: 0, retryable }
}

const row = (assetId: number, patch: Partial<FailedJobRow> = {}): FailedJobRow => ({
  assetId, fileName: `file_${assetId}.mov`, code: "corrupt", failedAt: Date.UTC(2026, 11, 12, 5, 3), offline: false, ...patch,
})
const page = (items: FailedJobRow[], total: number, nextCursor: number | null = null): FailedListPage => ({ items, nextCursor, total })

function setup(initial: JobSummary) {
  const api = createMockApi({ count: 10 })
  vi.spyOn(api, "jobSummary").mockResolvedValue(initial)
  vi.spyOn(api, "onJobsProgress").mockResolvedValue(() => {})
  const spies = {
    cancel: vi.spyOn(api, "jobsCancelPending"),
    list: vi.spyOn(api, "jobsFailedList"),
    dismiss: vi.spyOn(api, "jobsDismissFailed"),
    retry: vi.spyOn(api, "jobsRetryFailed"),
  }
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  render(
    <QueryClientProvider client={queryClient}>
      <ApiProvider api={api}>
        <StatusBar />
      </ApiProvider>
    </QueryClientProvider>
  )
  return { ...spies, user: userEvent.setup() }
}

async function openPopover(user: ReturnType<typeof userEvent.setup>) {
  // 대기 작업이 있으면 트리거에 "백그라운드 작업" 글자 대신 종류별 칩이 보인다 — 팝오버 트리거(aria-haspopup)로 찾는다
  await waitFor(() => expect(document.querySelector("[aria-haspopup=dialog]")).not.toBeNull())
  await user.click(document.querySelector("[aria-haspopup=dialog]") as HTMLElement)
  return screen.findByRole("table")
}
// 팝오버 본문도 role="dialog" 라 실패 목록 대화상자는 제목으로 구분한다
const FAILED_DIALOG = /실패 .*건$/
const rowOf = (table: HTMLElement, name: string) => within(table).getByRole("rowheader", { name }).closest("tr")!

describe("JobQueuePopover count buttons", () => {
  it("T-ui-dismiss-01 [Boundary] pending/failed counts are buttons only when n>0; 0, index failures and scene/plugin failures stay plain text", async () => {
    // Arrange
    const { user } = setup(summary({ meta: 2, thumb: 0, scene: 4, plugin: 1, index: 7 }, { meta: 5, scene: 3 }))
    const table = await openPopover(user)
    // Assert: 메타 — 대기·실패 모두 버튼
    const meta = rowOf(table, "메타데이터")
    expect(within(meta).getByRole("button", { name: "메타데이터 대기 5건 삭제" }).textContent).toBe("5")
    expect(within(meta).getByRole("button", { name: "메타데이터 실패 2건 보기" }).textContent).toBe("2")
    // 썸네일 0/0 — 일반 숫자
    const thumb = rowOf(table, "썸네일")
    expect(within(thumb).queryByRole("button", { name: /대기|보기/ })).toBeNull()
    expect(within(thumb).getAllByRole("cell")[0].textContent).toBe("0")
    // 장면 검출 — 대기는 삭제 가능, 실패 4 는 일반 숫자 (D8)
    const scene = rowOf(table, "장면 검출")
    expect(within(scene).getByRole("button", { name: "장면 검출 대기 3건 삭제" })).toBeTruthy()
    expect(within(scene).queryByRole("button", { name: /실패 .*보기/ })).toBeNull()
    expect(within(scene).getAllByRole("cell")[2].textContent).toBe("4")
    // 플러그인 실패, 검색 색인 실패 — 버튼 아님
    expect(within(rowOf(table, "플러그인")).queryByRole("button", { name: /보기/ })).toBeNull()
    expect(within(rowOf(table, "검색 색인")).queryByRole("button", { name: /보기|삭제/ })).toBeNull()
  })
})

describe("pending cancel dialog", () => {
  it("T-ui-dismiss-02 [Happy] clicking the pending count confirms, then jobsCancelPending(kind) updates the table from the returned summary", async () => {
    // Arrange
    const { user, cancel } = setup(summary({}, { thumb: 120 }))
    cancel.mockResolvedValue({ removed: 120, summary: summary({}) })
    const table = await openPopover(user)
    // Act
    await user.click(within(table).getByRole("button", { name: "썸네일 대기 120건 삭제" }))
    const dialog = await screen.findByRole("alertdialog")
    // Assert: 확인 전에는 호출 없음, 실행 중 작업 유지 문구
    expect(cancel).not.toHaveBeenCalled()
    expect(within(dialog).getByText(/대기 중인 120건을 삭제합니다/)).toBeTruthy()
    expect(within(dialog).queryByText(/중복 검사 대상에서 빠집니다/)).toBeNull()
    await user.click(within(dialog).getByRole("button", { name: "삭제" }))
    expect(cancel).toHaveBeenCalledWith("thumb")
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull())
    // 팝오버는 열린 채 유지되고 반환된 요약이 반영된다
    await waitFor(() => expect(within(rowOf(table, "썸네일")).getAllByRole("cell")[0].textContent).toBe("0"))
    expect(toast.success).toHaveBeenCalledTimes(1)
  })

  it("T-ui-dismiss-02a [Boundary] [취소] closes without calling jobsCancelPending", async () => {
    const { user, cancel } = setup(summary({}, { ai: 53 }))
    const table = await openPopover(user)
    await user.click(within(table).getByRole("button", { name: "AI 분석·자막 대기 53건 삭제" }))
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "취소" }))
    expect(cancel).not.toHaveBeenCalled()
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull())
  })

  it("T-ui-dismiss-02b [External] a rejected cancel shows an error toast and keeps the dialog open", async () => {
    const { user, cancel } = setup(summary({}, { meta: 2 }))
    const err: CommandError = { code: "internal", message: "x" }
    cancel.mockRejectedValue(err)
    const table = await openPopover(user)
    await user.click(within(table).getByRole("button", { name: "메타데이터 대기 2건 삭제" }))
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "삭제" }))
    await waitFor(() => expect(toast.error).toHaveBeenCalledTimes(1))
    expect(screen.getByRole("alertdialog")).toBeTruthy()
  })

  it("T-ui-dismiss-02c [Business rule] the hash dialog adds the duplicate-check warning (D12)", async () => {
    const { user } = setup(summary({}, { hash: 9 }))
    const table = await openPopover(user)
    await user.click(within(table).getByRole("button", { name: "중복 검사 대기 9건 삭제" }))
    expect(within(await screen.findByRole("alertdialog")).getByText(/중복 검사 대상에서 빠집니다/)).toBeTruthy()
  })
})

describe("failed list dialog", () => {
  it("T-ui-dismiss-03 [Happy] lists the first page with translated causes, offline badge and fallback name, then fetches the next page by cursor", async () => {
    // Arrange
    const { user, list } = setup(summary({ meta: 3 }))
    list
      .mockResolvedValueOnce(page([row(1), row(2, { fileName: null, code: "brand_new", offline: true })], 3, 2))
      .mockResolvedValueOnce(page([row(5, { code: "timeout" })], 3))
    const table = await openPopover(user)
    // Act
    await user.click(within(table).getByRole("button", { name: "메타데이터 실패 3건 보기" }))
    const dialog = await screen.findByRole("dialog", { name: FAILED_DIALOG })
    // Assert: 첫 페이지
    expect(await within(dialog).findByText("file_1.mov")).toBeTruthy()
    expect(list).toHaveBeenNthCalledWith(1, "meta", null, 100)
    expect(within(dialog).getByText("메타데이터 실패 3건")).toBeTruthy()
    expect(within(dialog).getAllByText("파일이 손상되었거나 지원하지 않는 형식입니다").length).toBe(1)
    expect(within(dialog).getByText("알 수 없는 오류로 처리하지 못했습니다")).toBeTruthy() // 알 수 없는 코드 → 일반 문구
    expect(within(dialog).getByText("(파일명 없음)")).toBeTruthy()
    expect(within(dialog).getByText("오프라인")).toBeTruthy()
    // 다음 페이지 — 커서 = 직전 nextCursor
    expect(await within(dialog).findByText("file_5.mov")).toBeTruthy()
    expect(list).toHaveBeenNthCalledWith(2, "meta", 2, 100)
    expect(within(dialog).getByText("처리 시간이 초과되었습니다")).toBeTruthy()
  })

  it("T-ui-dismiss-03b [Happy] AI causes use aiErrorText; unknown AI codes fall back to the generic text", async () => {
    const { user, list } = setup(summary({ ai: 2 }))
    list.mockResolvedValue(page([row(1, { code: "rate_limited" }), row(2, { code: "zzz" })], 2))
    const table = await openPopover(user)
    await user.click(within(table).getByRole("button", { name: "AI 분석·자막 실패 2건 보기" }))
    const dialog = await screen.findByRole("dialog", { name: FAILED_DIALOG })
    expect(await within(dialog).findByText("요청 한도를 초과했습니다.")).toBeTruthy()
    expect(within(dialog).getByText("알 수 없는 오류")).toBeTruthy()
    expect(list).toHaveBeenCalledWith("ai", null, 100)
  })

  it("T-ui-dismiss-04 [Happy] selection enables the buttons; retry/dismiss(selected)/dismiss(all) call the contract, refresh the list and take the returned summary", async () => {
    // Arrange
    const { user, list, retry, dismiss } = setup(summary({ thumb: 2 }))
    list.mockResolvedValueOnce(page([row(1), row(2)], 2))
    const table = await openPopover(user)
    await user.click(within(table).getByRole("button", { name: "썸네일 실패 2건 보기" }))
    const dialog = await screen.findByRole("dialog", { name: FAILED_DIALOG })
    await within(dialog).findByText("file_1.mov")
    const retryBtn = within(dialog).getByRole("button", { name: "선택 다시 시도" })
    const dismissSel = within(dialog).getByRole("button", { name: "선택 삭제" })
    // Assert: 선택 0 이면 비활성
    expect(retryBtn).toHaveProperty("disabled", true)
    expect(dismissSel).toHaveProperty("disabled", true)
    expect(within(dialog).getByText("0건 선택")).toBeTruthy()
    // Act: 두 행 선택 → 다시 시도
    await user.click(within(dialog).getByRole("checkbox", { name: "file_1.mov 선택" }))
    await user.click(within(dialog).getByRole("checkbox", { name: "file_2.mov 선택" }))
    expect(within(dialog).getByText("2건 선택")).toBeTruthy()
    retry.mockResolvedValue({ reset: { thumb: 2 }, summary: summary({}), skipped: 0 })
    list.mockResolvedValueOnce(page([], 0))
    await user.click(retryBtn)
    // Assert
    expect(retry).toHaveBeenCalledWith("thumb", [1, 2])
    await waitFor(() => expect(list).toHaveBeenCalledTimes(2)) // 목록 무효화
    expect(await within(dialog).findByText("실패한 작업이 없습니다")).toBeTruthy()
    // qk.jobs 갱신 — 대화상자를 닫아도 팝오버는 열려 있다
    await user.keyboard("{Escape}")
    await waitFor(() => expect(screen.queryByRole("dialog", { name: FAILED_DIALOG })).toBeNull())
    expect(within(rowOf(table, "썸네일")).getAllByRole("cell")[2].textContent).toBe("0")

    expect(dismiss).not.toHaveBeenCalled()
  })

  it("T-ui-dismiss-04b [Happy] [선택 삭제] and [모두 삭제] ask for confirmation first, [취소] makes no call, confirm passes ids or null", async () => {
    // Arrange
    const { user, list, dismiss } = setup(summary({ hash: 2 }))
    list.mockResolvedValue(page([row(7), row(8)], 2))
    dismiss.mockResolvedValue({ dismissed: 1, skipped: 1, summary: summary({ hash: 1 }) })
    const table = await openPopover(user)
    await user.click(within(table).getByRole("button", { name: "중복 검사 실패 2건 보기" }))
    const dialog = await screen.findByRole("dialog", { name: FAILED_DIALOG })
    await within(dialog).findByText("file_7.mov")
    // Act: 선택 삭제 → 취소
    await user.click(within(dialog).getByRole("checkbox", { name: "file_7.mov 선택" }))
    await user.click(within(dialog).getByRole("button", { name: "선택 삭제" }))
    let confirm = await screen.findByRole("alertdialog")
    expect(within(confirm).getByText("선택한 1건의 실패 정보 삭제")).toBeTruthy()
    await user.click(within(confirm).getByRole("button", { name: "취소" }))
    expect(dismiss).not.toHaveBeenCalled()
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull())
    // Act: 선택 삭제 → 확인
    await user.click(within(dialog).getByRole("button", { name: "선택 삭제" }))
    confirm = await screen.findByRole("alertdialog")
    await user.click(within(confirm).getByRole("button", { name: "삭제" }))
    // Assert
    expect(dismiss).toHaveBeenNthCalledWith(1, "hash", [7])
    await waitFor(() => expect(toast.success).toHaveBeenCalledTimes(1))
    expect(toast.info).toHaveBeenCalledTimes(1) // skipped 안내
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull())
    // Act: 모두 삭제 → 확인 → ids = null
    await user.click(within(dialog).getByRole("button", { name: "모두 삭제" }))
    confirm = await screen.findByRole("alertdialog")
    expect(within(confirm).getByText("중복 검사 실패 2건 모두 삭제")).toBeTruthy()
    await user.click(within(confirm).getByRole("button", { name: "삭제" }))
    expect(dismiss).toHaveBeenNthCalledWith(2, "hash", null)
  })

  it("T-ui-dismiss-04c [External] a rejected dismiss shows an error toast and keeps the confirm dialog open", async () => {
    const { user, list, dismiss } = setup(summary({ meta: 1 }))
    list.mockResolvedValue(page([row(3)], 1))
    dismiss.mockRejectedValue({ code: "not_found", message: "x" } satisfies CommandError)
    const table = await openPopover(user)
    await user.click(within(table).getByRole("button", { name: "메타데이터 실패 1건 보기" }))
    const dialog = await screen.findByRole("dialog", { name: FAILED_DIALOG })
    await within(dialog).findByText("file_3.mov")
    await user.click(within(dialog).getByRole("button", { name: "모두 삭제" }))
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "삭제" }))
    await waitFor(() => expect(toast.error).toHaveBeenCalledTimes(1))
    expect(screen.getByRole("alertdialog")).toBeTruthy()
  })

  it("T-ui-dismiss-05 [Boundary] shows aria-busy while loading, then the empty state (icon + title + description) for an empty list", async () => {
    // Arrange
    const { user, list } = setup(summary({ meta: 1 }))
    let release: (p: FailedListPage) => void = () => {}
    list.mockReturnValue(new Promise<FailedListPage>((resolve) => (release = resolve)))
    const table = await openPopover(user)
    // Act
    await user.click(within(table).getByRole("button", { name: "메타데이터 실패 1건 보기" }))
    const dialog = await screen.findByRole("dialog", { name: FAILED_DIALOG })
    // Assert: 로딩 중
    expect(dialog.querySelector("[aria-busy]")?.getAttribute("aria-busy")).toBe("true")
    release(page([], 0))
    // 빈 상태
    expect(await within(dialog).findByText("실패한 작업이 없습니다")).toBeTruthy()
    expect(within(dialog).getByText("실패 정보를 삭제했거나 모두 다시 처리되었습니다.")).toBeTruthy()
    await waitFor(() => expect(dialog.querySelector("[aria-busy]")?.getAttribute("aria-busy")).toBe("false"))
  })

  it("T-ui-dismiss-05b [Business rule] clicking a file name opens that asset's detail (selectOnly) and closes the dialog", async () => {
    const { user, list } = setup(summary({ thumb: 1 }))
    list.mockResolvedValue(page([row(42)], 1))
    const table = await openPopover(user)
    await user.click(within(table).getByRole("button", { name: "썸네일 실패 1건 보기" }))
    await user.click(await screen.findByRole("button", { name: "file_42.mov" }))
    expect(useSelectionStore.getState().activeId).toBe(42)
    expect([...useSelectionStore.getState().ids]).toEqual([42])
    await waitFor(() => expect(screen.queryByRole("dialog", { name: FAILED_DIALOG })).toBeNull())
  })

  it("T-ui-dismiss-05c [External] a failed list load shows an inline alert", async () => {
    const { user, list } = setup(summary({ meta: 1 }))
    list.mockRejectedValue({ code: "internal", message: "x" } satisfies CommandError)
    const table = await openPopover(user)
    await user.click(within(table).getByRole("button", { name: "메타데이터 실패 1건 보기" }))
    expect(await within(await screen.findByRole("dialog", { name: FAILED_DIALOG })).findByRole("alert")).toBeTruthy()
  })
})

describe("mock API (mock-ops)", () => {
  it("T-ui-dismiss-06 [Happy] the mock follows the contract shape: paged keyset list, dismiss lowers the total and retryable, retry by ids, invalid input", async () => {
    // Arrange
    const api = createMockApi({ count: 4000 })
    const first = await api.jobsFailedList("thumb", null, 5)
    expect(first.total).toBeGreaterThan(5)
    expect(first.items).toHaveLength(5)
    expect(first.nextCursor).toBe(first.items[4].assetId)
    expect(Object.keys(first.items[0]).sort()).toEqual(["assetId", "code", "failedAt", "fileName", "offline"])
    // 다음 페이지는 커서 뒤에서 시작 (중복·누락 없음)
    const second = await api.jobsFailedList("thumb", first.nextCursor, 5)
    expect(second.items[0].assetId).toBeGreaterThan(first.items[4].assetId)
    // Act: 정리
    const ids = [first.items[0].assetId, first.items[1].assetId]
    const d = await api.jobsDismissFailed("thumb", ids)
    // Assert
    expect(d).toMatchObject({ dismissed: 2, skipped: 0 })
    expect(d.summary.retryable.thumb).toBe(first.total - 2)
    expect((await api.jobsFailedList("thumb", null, 500)).total).toBe(first.total - 2)
    // 이미 정리한 id 는 skipped, 잘못된 입력은 invalid_input, 없는 id 는 not_found
    expect((await api.jobsDismissFailed("thumb", [ids[0]])).skipped).toBe(1)
    await expect(api.jobsDismissFailed("thumb", [])).rejects.toMatchObject({ code: "invalid_input" })
    await expect(api.jobsDismissFailed("thumb", [10_000_000])).rejects.toMatchObject({ code: "not_found" })
    await expect(api.jobsFailedList("thumb", 0, 5)).rejects.toMatchObject({ code: "invalid_input" })
    // 자산 지정 재시도는 정리 표시를 풀고 대기로 되돌린다
    const r = await api.jobsRetryFailed("thumb", [ids[0]])
    expect(r.reset.thumb).toBe(1)
    expect(r.skipped).toBe(0)
    // 대기 삭제: removed 는 대기 수, 실행 중 아님, scan 은 invalid_input
    const before = (await api.jobSummary()).counts.thumb.pending
    const c = await api.jobsCancelPending("thumb")
    expect(c.removed).toBe(before)
    expect(c.summary.counts.thumb.pending).toBe(0)
    await expect(api.jobsCancelPending("scan" as never)).rejects.toMatchObject({ code: "invalid_input" })
  })
})

describe("popover stays open around child dialogs", () => {
  it("T-ui-dismiss-09 [Regression] pending dialog: confirm keeps the popover open with the new count; [취소] and Escape close only the dialog", async () => {
    // Arrange
    const { user, cancel } = setup(summary({}, { thumb: 120, meta: 4 }))
    cancel.mockResolvedValue({ removed: 120, summary: summary({}, { meta: 4 }) })
    const table = await openPopover(user)
    // Act/Assert: [취소]
    await user.click(within(table).getByRole("button", { name: "썸네일 대기 120건 삭제" }))
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "취소" }))
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull())
    expect(screen.getByRole("heading", { name: "백그라운드 작업" })).toBeTruthy()
    // Act/Assert: Escape — 대화상자만 닫힌다
    await user.click(within(table).getByRole("button", { name: "썸네일 대기 120건 삭제" }))
    await screen.findByRole("alertdialog")
    await user.keyboard("{Escape}")
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull())
    expect(screen.getByRole("heading", { name: "백그라운드 작업" })).toBeTruthy()
    // Act/Assert: 확인 — 팝오버 유지 + 새 숫자
    await user.click(within(table).getByRole("button", { name: "썸네일 대기 120건 삭제" }))
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "삭제" }))
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull())
    expect(screen.getByRole("heading", { name: "백그라운드 작업" })).toBeTruthy()
    await waitFor(() => expect(within(rowOf(table, "썸네일")).getAllByRole("cell")[0].textContent).toBe("0"))
    expect(within(rowOf(table, "메타데이터")).getAllByRole("cell")[0].textContent).toBe("4")
  })

  it("T-ui-dismiss-09b [Regression] failed-list dialog: its confirm and Escape keep the popover open, which shows the updated failed count", async () => {
    // Arrange
    const { user, list, dismiss } = setup(summary({ thumb: 2 }))
    list.mockResolvedValue(page([row(1), row(2)], 2))
    dismiss.mockResolvedValue({ dismissed: 2, skipped: 0, summary: summary({}) })
    const table = await openPopover(user)
    await user.click(within(table).getByRole("button", { name: "썸네일 실패 2건 보기" }))
    const dialog = await screen.findByRole("dialog", { name: FAILED_DIALOG })
    await within(dialog).findByText("file_1.mov")
    // Act: 확인 대화상자에서 Escape — 확인만 닫힌다
    await user.click(within(dialog).getByRole("button", { name: "모두 삭제" }))
    await screen.findByRole("alertdialog")
    await user.keyboard("{Escape}")
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull())
    expect(screen.getByRole("dialog", { name: FAILED_DIALOG })).toBeTruthy()
    // Act: 확인 → 삭제
    await user.click(within(dialog).getByRole("button", { name: "모두 삭제" }))
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "삭제" }))
    await waitFor(() => expect(dismiss).toHaveBeenCalledWith("thumb", null))
    // 목록 대화상자 Escape — 대화상자만 닫힌다
    await user.keyboard("{Escape}")
    await waitFor(() => expect(screen.queryByRole("dialog", { name: FAILED_DIALOG })).toBeNull())
    // Assert: 팝오버 유지 + 갱신된 숫자
    expect(screen.getByRole("heading", { name: "백그라운드 작업" })).toBeTruthy()
    expect(within(rowOf(table, "썸네일")).getAllByRole("cell")[2].textContent).toBe("0")
  })

  it("T-ui-dismiss-09c [Boundary] with no dialog open, Escape and an outside click still close the popover", async () => {
    const { user } = setup(summary({}, { thumb: 3 }))
    await openPopover(user)
    await user.keyboard("{Escape}")
    await waitFor(() => expect(screen.queryByRole("table")).toBeNull())
    await openPopover(user)
    await user.click(document.body)
    await waitFor(() => expect(screen.queryByRole("table")).toBeNull())
  })
})
