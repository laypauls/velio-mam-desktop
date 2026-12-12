// Categories: Happy (T-ui-faces-02 notice flow, 03 already accepted, 07 pause/retry) / Business rule (T-ui-faces-01 default OFF, 05 disable with delete, 06 delete all) / External (T-ui-faces-04 invalid_input, 06b failure)
import { screen, waitFor, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { toast } from "sonner"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { facesApi, renderWithApi, SEEDED } from "@/test/faces"
import { stubLayout } from "@/test/layout"
import { LocalModelsSection } from "../ai/LocalModelsSection"
import { FacesSection } from "./FacesSection"

vi.mock("sonner", () => ({ Toaster: () => null, toast: { error: vi.fn(), success: vi.fn(), info: vi.fn(), warning: vi.fn() } }))

beforeEach(() => {
  stubLayout()
  Element.prototype.hasPointerCapture ??= () => false
  Element.prototype.scrollIntoView ??= () => undefined
})
afterEach(() => {
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
  vi.clearAllMocks()
})

/** 얼굴 인식 모델 목록은 "로컬 모델" 섹션에 있다 — 두 섹션을 함께 그린다 */
const both = (
  <>
    <FacesSection />
    <LocalModelsSection />
  </>
)
const toggle = () => screen.getByRole("switch", { name: "얼굴 인식 · 인물 묶기" })
const ready = async () => await waitFor(() => expect(toggle()).toBeEnabled())

describe("faces settings section", () => {
  it("T-ui-faces-01 [Business rule] defaults to OFF with the local-only note, no model/progress rows, and a delete zone", async () => {
    // Arrange + Act
    renderWithApi(both, facesApi())
    await ready()
    // Assert
    expect(toggle()).not.toBeChecked()
    expect(screen.getByText(/이 PC 안에서만 처리하며 외부로 보내지 않습니다/)).toBeInTheDocument()
    expect(screen.queryByRole("list", { name: "얼굴 인식 모델" })).not.toBeInTheDocument()
    expect(screen.queryByRole("progressbar")).not.toBeInTheDocument()
    expect(screen.getByRole("button", { name: "모두 삭제" })).toBeInTheDocument()
  })

  it("T-ui-faces-02 [Happy] first enable shows the notice; cancel changes nothing; confirm records the notice THEN enables", async () => {
    // Arrange
    const user = userEvent.setup()
    const api = facesApi()
    const accept = vi.spyOn(api, "facesSetNoticeAccepted")
    const enable = vi.spyOn(api, "facesSetEnabled")
    renderWithApi(both, api)
    await ready()
    // Act 1: 켜기 → 안내 → 취소
    await user.click(toggle())
    const dialog = await screen.findByRole("dialog", { name: "얼굴 인식을 켤까요?" })
    expect(within(dialog).getByText(/얼굴 모델\(약 .+\)을 받습니다/)).toBeInTheDocument()
    expect(within(dialog).getByText(/다른 사람의 얼굴도 처리됩니다/)).toBeInTheDocument()
    await user.click(within(dialog).getByRole("button", { name: "취소" }))
    // Assert 1
    expect(accept).not.toHaveBeenCalled()
    expect(enable).not.toHaveBeenCalled()
    expect(toggle()).not.toBeChecked()
    // Act 2: 다시 켜기 → 확인 (스파이는 호출을 그대로 mock API 에 넘긴다)
    await user.click(toggle())
    await user.click(within(await screen.findByRole("dialog", { name: "얼굴 인식을 켤까요?" })).getByRole("button", { name: "켜기" }))
    // Assert 2
    await waitFor(() => expect(toggle()).toBeChecked())
    expect(accept).toHaveBeenCalledWith(true)
    expect(accept.mock.invocationCallOrder[0]).toBeLessThan(enable.mock.invocationCallOrder[0])
    expect(await screen.findByRole("list", { name: "얼굴 인식 모델" })).toBeInTheDocument()
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument()
  })

  it("T-ui-faces-03 [Boundary] when the notice was already accepted, enabling skips the dialog and does not re-send the acceptance", async () => {
    // Arrange
    const user = userEvent.setup()
    const api = facesApi({ noticeAccepted: true })
    const accept = vi.spyOn(api, "facesSetNoticeAccepted")
    renderWithApi(<FacesSection />, api)
    await ready()
    // Act
    await user.click(toggle())
    // Assert
    await waitFor(() => expect(toggle()).toBeChecked())
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument()
    expect(accept).not.toHaveBeenCalled()
  })

  it("T-ui-faces-04 [External] invalid_input on enable (notice not recorded) stays inline and the switch remains OFF; a failure inside the notice dialog is shown in the dialog", async () => {
    // Arrange: 안내를 이미 확인한 것으로 보이지만 서버가 거부하는 경우
    const user = userEvent.setup()
    const api = facesApi({ noticeAccepted: true })
    vi.spyOn(api, "facesSetEnabled").mockRejectedValue({ code: "invalid_input", message: "notice not accepted" })
    renderWithApi(<FacesSection />, api)
    await ready()
    // Act 1
    await user.click(toggle())
    // Assert 1
    expect(await screen.findByRole("alert")).toHaveTextContent("입력값이 올바르지 않습니다.")
    expect(toggle()).not.toBeChecked()
  })

  it("T-ui-faces-04b [External] a failure while confirming the notice keeps the dialog open with an alert", async () => {
    // Arrange
    const user = userEvent.setup()
    const api = facesApi()
    vi.spyOn(api, "facesSetNoticeAccepted").mockRejectedValue({ code: "internal", message: "boom" })
    renderWithApi(<FacesSection />, api)
    await ready()
    const sw = toggle()
    // Act
    await user.click(toggle())
    const dialog = await screen.findByRole("dialog", { name: "얼굴 인식을 켤까요?" })
    await user.click(within(dialog).getByRole("button", { name: "켜기" }))
    // Assert
    expect(await within(dialog).findByRole("alert")).toBeInTheDocument()
    expect(sw).not.toBeChecked()
  })

  it("T-ui-faces-05 [Business rule] turning OFF asks first: plain OFF keeps data; with 인물 데이터도 삭제 the data goes too; cancel does nothing", async () => {
    // Arrange
    const user = userEvent.setup()
    const api = facesApi(SEEDED)
    const set = vi.spyOn(api, "facesSetEnabled")
    renderWithApi(<FacesSection />, api)
    await waitFor(() => expect(toggle()).toBeChecked())
    // Act 1: 취소
    await user.click(toggle())
    let dialog = await screen.findByRole("alertdialog", { name: "얼굴 인식을 끌까요?" })
    await user.click(within(dialog).getByRole("button", { name: "취소" }))
    // Assert 1
    expect(set).not.toHaveBeenCalled()
    expect(toggle()).toBeChecked()
    // Act 2: 삭제 체크 + 끄기
    await user.click(toggle())
    dialog = await screen.findByRole("alertdialog", { name: "얼굴 인식을 끌까요?" })
    const check = within(dialog).getByRole("checkbox", { name: "인물 데이터도 삭제" })
    expect(check).not.toBeChecked()
    await user.click(check)
    await user.click(within(dialog).getByRole("button", { name: "끄기" }))
    // Assert 2
    await waitFor(() => expect(set).toHaveBeenCalledWith(false, true))
    await waitFor(() => expect(toggle()).not.toBeChecked())
    expect((await api.personsList()).items).toHaveLength(0)
  })

  it("T-ui-faces-05b [Business rule] plain OFF sends deleteData=false and keeps the stored faces (shown as kept)", async () => {
    // Arrange
    const user = userEvent.setup()
    const api = facesApi(SEEDED)
    const set = vi.spyOn(api, "facesSetEnabled")
    renderWithApi(<FacesSection />, api)
    await waitFor(() => expect(toggle()).toBeChecked())
    // Act
    await user.click(toggle())
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "끄기" }))
    // Assert
    await waitFor(() => expect(set).toHaveBeenCalledWith(false, false))
    expect(await screen.findByText(/꺼져 있어도 얼굴 10개 · 인물 3명은 보관됩니다/)).toBeInTheDocument()
  })

  it("T-ui-faces-06 [Business rule] delete-all needs the confirm dialog; confirming calls facesDeleteAll, reports the counts and turns the feature off", async () => {
    // Arrange
    const user = userEvent.setup()
    const api = facesApi(SEEDED)
    const del = vi.spyOn(api, "facesDeleteAll")
    renderWithApi(<FacesSection />, api)
    await waitFor(() => expect(toggle()).toBeChecked())
    // Act 1: 열었다 취소
    await user.click(screen.getByRole("button", { name: "모두 삭제" }))
    let dialog = await screen.findByRole("alertdialog", { name: "인물 데이터를 모두 삭제할까요?" })
    expect(within(dialog).getByText(/이전에 만든 백업에는 얼굴 데이터가 남아 있을 수 있습니다/)).toBeInTheDocument()
    await user.click(within(dialog).getByRole("button", { name: "취소" }))
    // Assert 1
    expect(del).not.toHaveBeenCalled()
    // Act 2: 확인
    await user.click(screen.getByRole("button", { name: "모두 삭제" }))
    dialog = await screen.findByRole("alertdialog")
    await user.click(within(dialog).getByRole("button", { name: "모두 삭제" }))
    // Assert 2
    await waitFor(() => expect(del).toHaveBeenCalledTimes(1))
    await waitFor(() => expect(toggle()).not.toBeChecked())
    expect(toast.success).toHaveBeenCalledWith("얼굴 10개 · 인물 3명을 삭제했습니다")
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument()
  })

  it("T-ui-faces-06b [External] a failed delete-all keeps the dialog open with an inline alert and does not toast success", async () => {
    // Arrange
    const user = userEvent.setup()
    const api = facesApi(SEEDED)
    vi.spyOn(api, "facesDeleteAll").mockRejectedValue({ code: "internal", message: "boom" })
    renderWithApi(<FacesSection />, api)
    await waitFor(() => expect(toggle()).toBeChecked())
    const sw = toggle()
    // Act
    await user.click(screen.getByRole("button", { name: "모두 삭제" }))
    const dialog = await screen.findByRole("alertdialog")
    await user.click(within(dialog).getByRole("button", { name: "모두 삭제" }))
    // Assert
    expect(await within(dialog).findByRole("alert")).toBeInTheDocument()
    expect(toast.success).not.toHaveBeenCalled()
    expect(sw).toBeChecked()
  })

  it("T-ui-faces-07 [Happy] enabled state shows models, progress, retry for failures and pause/resume through the AI job kind", async () => {
    // Arrange
    const user = userEvent.setup()
    const api = facesApi({ ...SEEDED, failed: 2, modelsMissing: true })
    const pause = vi.spyOn(api, "pauseJobs")
    const resume = vi.spyOn(api, "resumeJobs")
    const retry = vi.spyOn(api, "facesRetryFailed")
    renderWithApi(both, api)
    const models = await screen.findByRole("list", { name: "얼굴 인식 모델" })
    expect(within(models).getByText("YuNet")).toBeInTheDocument()
    expect(within(models).getAllByText("없음")).toHaveLength(2)
    expect(screen.getByText("실패 2건")).toBeInTheDocument()
    // Act 1: 일시정지
    await user.click(screen.getByRole("button", { name: "일시정지" }))
    // Assert 1
    await waitFor(() => expect(pause).toHaveBeenCalledWith("ai"))
    expect(await screen.findByRole("button", { name: "재개" })).toBeInTheDocument()
    // Act 2: 재개 + 재시도
    await user.click(screen.getByRole("button", { name: "재개" }))
    await waitFor(() => expect(resume).toHaveBeenCalledWith("ai"))
    await user.click(screen.getByRole("button", { name: "다시 시도" }))
    // Assert 2
    await waitFor(() => expect(retry).toHaveBeenCalledTimes(1))
    expect(toast.info).toHaveBeenCalledWith("실패한 2건을 다시 대기시켰습니다")
    await waitFor(() => expect(screen.queryByText("실패 2건")).not.toBeInTheDocument())
  })
})
