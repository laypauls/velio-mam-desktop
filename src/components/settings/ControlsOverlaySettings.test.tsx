// Categories: Happy (T-ui-ovl-01 default off + save) / Validation (T-ui-ovl-02 mock rejects non-boolean)
import { waitFor, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { afterEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { createMockApi } from "@/lib/api/mock"
import type { CommandError, SettingsPatch } from "@/lib/ipc-contract"
import { renderApp, stubLayout } from "@/test/layout"
import { openSettingsPage } from "@/test/settings"

afterEach(() => {
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe("settings > player > controls overlay", () => {
  it("T-ui-ovl-01 [Happy] the switch is off by default (fixed bar) and turning it on saves playerControlsOverlay=true", async () => {
    // Arrange
    stubLayout()
    Element.prototype.hasPointerCapture ??= () => false
    Element.prototype.scrollIntoView ??= () => undefined
    const api = createMockApi({ count: 5 })
    const update = vi.spyOn(api, "updateSettings")
    const user = userEvent.setup()
    renderApp(api)
    const page = await openSettingsPage(user, "플레이어")
    const toggle = await within(page).findByRole("switch", { name: "영상 위에 컨트롤 표시" })
    expect(toggle).not.toBeChecked()
    // Act
    await user.click(toggle)
    // Assert
    await waitFor(() => expect(update).toHaveBeenLastCalledWith({ playerControlsOverlay: true }))
    expect((await api.getSettings()).playerControlsOverlay).toBe(true)
    await waitFor(() => expect(toggle).toBeChecked())
  })

  it("T-ui-ovl-02 [Validation] the mock rejects a non-boolean value with invalid_input and keeps the stored value", async () => {
    // Arrange
    const api = createMockApi({ count: 1 })
    const bad = { playerControlsOverlay: "yes" } as unknown as SettingsPatch
    // Act
    const error = await api.updateSettings(bad).then(
      () => null,
      (e: CommandError) => e
    )
    // Assert
    expect(error?.code).toBe("invalid_input")
    expect((await api.getSettings()).playerControlsOverlay).toBe(false)
  })
})
