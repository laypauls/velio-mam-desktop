// Categories: Happy (T-ui-fthr-01 default, 02 commit once) / Business rule (T-ui-fthr-03 disabled when OFF) / External (T-ui-fthr-04 failure reverts) / Boundary (T-ui-fthr-05 same value)
import { screen, waitFor } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { facesApi, renderWithApi, SEEDED } from "@/test/faces"
import { stubLayout } from "@/test/layout"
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
})

/** 묶기 기준은 「고급 설정」 안 — 접힌 줄을 펼친 뒤 슬라이더를 돌려준다 */
const slider = async () => {
  const trigger = await screen.findByRole("button", { name: /^고급 설정/ })
  if (trigger.getAttribute("aria-expanded") === "false") await userEvent.setup().click(trigger)
  return await screen.findByRole("slider", { name: "묶기 기준" })
}

describe("faces auto-grouping threshold", () => {
  it("T-ui-fthr-01 [Happy] shows the default 0.55 as a number, the end labels and the apply-from-now-on hint", async () => {
    // Arrange + Act
    renderWithApi(<FacesSection />, facesApi(SEEDED))
    const thumb = await slider()
    // Assert
    expect(thumb).toHaveAttribute("aria-valuemin", "0.4")
    expect(thumb).toHaveAttribute("aria-valuemax", "0.7")
    expect(thumb).toHaveAttribute("aria-valuenow", "0.55")
    expect(screen.getByText("0.55")).toBeInTheDocument()
    expect(screen.getByText("느슨함")).toBeInTheDocument()
    expect(screen.getByText("엄격함")).toBeInTheDocument()
    expect(screen.getByText("바꾼 기준은 앞으로 묶는 얼굴에만 적용됩니다.")).toBeInTheDocument()
  })

  it("T-ui-fthr-02 [Happy] a keyboard change saves once with the new value and the saved value is shown", async () => {
    // Arrange
    const user = userEvent.setup()
    const api = facesApi(SEEDED)
    const set = vi.spyOn(api, "facesSetGroupThreshold")
    renderWithApi(<FacesSection />, api)
    const thumb = await slider()
    // Act
    thumb.focus()
    await user.keyboard("{ArrowRight}")
    // Assert
    await waitFor(() => expect(set).toHaveBeenCalledTimes(1))
    expect(set).toHaveBeenCalledWith(0.56)
    await waitFor(() => expect(screen.getByText("0.56")).toBeInTheDocument())
    expect((await api.facesGetStatus()).groupThreshold).toBe(0.56)
  })

  it("T-ui-fthr-03 [Business rule] the slider is disabled while face recognition is OFF and nothing is saved", async () => {
    // Arrange
    const user = userEvent.setup()
    const api = facesApi()
    const set = vi.spyOn(api, "facesSetGroupThreshold")
    renderWithApi(<FacesSection />, api)
    const thumb = await slider()
    // Act
    thumb.focus()
    await user.keyboard("{ArrowRight}")
    // Assert
    expect(thumb).toHaveAttribute("data-disabled")
    expect(set).not.toHaveBeenCalled()
    expect(screen.getByText("0.55")).toBeInTheDocument()
  })

  it("T-ui-fthr-04 [External] a failed save reverts to the stored value and shows an inline alert", async () => {
    // Arrange
    const user = userEvent.setup()
    const api = facesApi(SEEDED)
    vi.spyOn(api, "facesSetGroupThreshold").mockRejectedValue({ code: "internal", message: "boom" })
    renderWithApi(<FacesSection />, api)
    const thumb = await slider()
    // Act
    thumb.focus()
    await user.keyboard("{ArrowRight}")
    // Assert
    expect(await screen.findByRole("alert")).toBeInTheDocument()
    await waitFor(() => expect(screen.getByText("0.55")).toBeInTheDocument())
    expect(screen.queryByText("0.56")).not.toBeInTheDocument()
    expect(thumb).toHaveAttribute("aria-valuenow", "0.55")
  })

  it("T-ui-fthr-05 [Boundary] at the maximum, ArrowRight does not change the value and does not call the command", async () => {
    // Arrange
    const user = userEvent.setup()
    const api = facesApi(SEEDED)
    const set = vi.spyOn(api, "facesSetGroupThreshold")
    renderWithApi(<FacesSection />, api)
    const thumb = await slider()
    // Act
    thumb.focus()
    await user.keyboard("{End}")
    await waitFor(() => expect(set).toHaveBeenCalledWith(0.7))
    await user.keyboard("{ArrowRight}")
    // Assert
    expect(set).toHaveBeenCalledTimes(1)
    expect(thumb).toHaveAttribute("aria-valuenow", "0.7")
  })
})
