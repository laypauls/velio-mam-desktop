// Categories: Happy (T-ui-subexport-01 default name + filter, saved toast) / Business rule (T-ui-subexport-02 managed-folder variant) / Validation (T-ui-subexport-03 cancel, rejection toasts)
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { render, screen, waitFor } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { toast } from "sonner"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { qk } from "@/hooks/keys"
import { ApiProvider, type UiApi } from "@/lib/api"
import { createMockApi } from "@/lib/api/mock"
import { SubtitleExportMenu } from "./SubtitleExportMenu"

vi.mock("sonner", () => ({ toast: { error: vi.fn(), success: vi.fn(), info: vi.fn(), warning: vi.fn() } }))

beforeEach(() => {
  Element.prototype.hasPointerCapture ??= () => false
  Element.prototype.scrollIntoView ??= () => undefined
})
afterEach(() => {
  vi.restoreAllMocks()
  vi.clearAllMocks()
})

async function mount() {
  const api: UiApi = createMockApi({ count: 10 })
  const detail = { ...(await api.getAssetDetail(1)), fileName: "2026_회의_03.mp4" }
  vi.spyOn(api, "getAssetDetail").mockResolvedValue(detail)
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  await qc.prefetchQuery({ queryKey: qk.asset(1), queryFn: () => api.getAssetDetail(1) })
  const pick = vi.spyOn(api, "pickSaveFile")
  const exp = vi.spyOn(api, "exportSubtitle")
  render(
    <QueryClientProvider client={qc}>
      <ApiProvider api={api}>
        <SubtitleExportMenu assetId={1} language="ko" />
      </ApiProvider>
    </QueryClientProvider>
  )
  return { pick, exp, user: userEvent.setup() }
}

async function choose(user: ReturnType<typeof userEvent.setup>, format: RegExp) {
  await user.click(screen.getByRole("button", { name: "내보내기" }))
  await user.click(await screen.findByRole("menuitem", { name: format }))
}

describe("SubtitleExportMenu", () => {
  it("T-ui-subexport-01 [Happy] SRT: save dialog gets 'stem.ko.srt' + a format filter, the chosen path is exported, success toast", async () => {
    // Arrange
    const { pick, exp, user } = await mount()
    pick.mockResolvedValue("D:\\out\\2026_회의_03.ko.srt")
    exp.mockResolvedValue({ bytesWritten: 120, insideManagedFolder: false })
    // Act
    await choose(user, /SubRip/)
    // Assert
    await waitFor(() => expect(exp).toHaveBeenCalledWith(1, "srt", "D:\\out\\2026_회의_03.ko.srt"))
    expect(pick).toHaveBeenCalledWith("2026_회의_03.ko.srt", [{ name: "SubRip (.srt) 자막", extensions: ["srt"] }])
    expect(toast.success).toHaveBeenCalledWith("자막을 저장했습니다.")
  })

  it("T-ui-subexport-02 [Business rule] inside a managed folder the success toast adds the next-scan note; WebVTT uses the .vtt name", async () => {
    // Arrange
    const { pick, exp, user } = await mount()
    pick.mockResolvedValue("D:\\media\\a.ko.vtt")
    exp.mockResolvedValue({ bytesWritten: 90, insideManagedFolder: true })
    // Act
    await choose(user, /WebVTT/)
    // Assert
    await waitFor(() => expect(toast.success).toHaveBeenCalledWith("자막을 저장했습니다. 다음 스캔부터 자막 파일로 함께 표시됩니다."))
    expect(pick).toHaveBeenCalledWith("2026_회의_03.ko.vtt", [{ name: "WebVTT (.vtt) 자막", extensions: ["vtt"] }])
  })

  it("T-ui-subexport-03 [Validation] cancelling the dialog exports nothing; invalid_input asks for another name/location; other errors use their own message", async () => {
    // Arrange
    const { pick, exp, user } = await mount()
    // Act 1: 취소
    pick.mockResolvedValueOnce(null)
    await choose(user, /SubRip/)
    // Assert 1
    await waitFor(() => expect(pick).toHaveBeenCalledTimes(1))
    expect(exp).not.toHaveBeenCalled()
    expect(toast.success).not.toHaveBeenCalled()
    expect(toast.error).not.toHaveBeenCalled()
    // Act 2: 같은 이름이 관리 폴더 안에 있어 거부
    pick.mockResolvedValueOnce("D:\\media\\a.ko.srt")
    exp.mockRejectedValueOnce({ code: "invalid_input", message: "exists_in_managed_folder" })
    await choose(user, /SubRip/)
    // Assert 2
    await waitFor(() => expect(toast.error).toHaveBeenCalledWith("관리 폴더에 같은 이름의 파일이 있습니다. 다른 이름으로 저장하세요."))
    // Act 3: 읽기 전용 등 입출력 오류
    pick.mockResolvedValueOnce("D:\\ro\\a.ko.srt")
    exp.mockRejectedValueOnce({ code: "io", message: "denied" })
    await choose(user, /SubRip/)
    // Assert 3
    await waitFor(() => expect(toast.error).toHaveBeenLastCalledWith("파일 입출력 중 오류가 발생했습니다."))
  })

  it("T-ui-subexport-04 [Validation] invalid_input reasons get their own message: app data folder, and any other bad path falls back to the generic one", async () => {
    // Arrange
    const { pick, exp, user } = await mount()
    // Act 1: 앱 데이터 폴더 안
    pick.mockResolvedValueOnce("C:\\MAMData\\a.srt")
    exp.mockRejectedValueOnce({ code: "invalid_input", message: "destPath is inside the app data folder" })
    await choose(user, /SubRip/)
    // Assert 1
    await waitFor(() => expect(toast.error).toHaveBeenLastCalledWith("앱 데이터 폴더(MAMData·백업) 안에는 저장할 수 없습니다. 다른 위치를 선택하세요."))
    // Act 2: 그 밖의 잘못된 경로
    pick.mockResolvedValueOnce("D:\\x\\CON.srt")
    exp.mockRejectedValueOnce({ code: "invalid_input", message: "destPath is a reserved name" })
    await choose(user, /SubRip/)
    // Assert 2
    await waitFor(() => expect(toast.error).toHaveBeenLastCalledWith(expect.stringContaining("같은 이름의 파일이 이미 있거나 이름이 올바르지 않습니다")))
  })
})
