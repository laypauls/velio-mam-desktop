// Categories: Happy (T-ui-settings-10 changed value, 12 reverting) / Boundary (T-ui-settings-11 equal to default) / External (T-ui-settings-13 defaults query failure) / Business rule (T-ui-settings-14 AI schedule)
import { waitFor, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { afterEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { createMockApi } from "@/lib/api/mock"
import type { SettingsPatch } from "@/lib/ipc-contract"
import { renderApp, stubLayout } from "@/test/layout"
import { expandAdvanced, openSettingsPage } from "@/test/settings"

afterEach(() => {
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

async function setup(menu: string, patch: SettingsPatch = {}, mutate?: (api: ReturnType<typeof createMockApi>) => void) {
  stubLayout()
  Element.prototype.hasPointerCapture ??= () => false
  Element.prototype.scrollIntoView ??= () => undefined
  const api = createMockApi({ count: 20 })
  if (Object.keys(patch).length > 0) await api.updateSettings(patch)
  mutate?.(api)
  const user = userEvent.setup()
  renderApp(api)
  const page = await openSettingsPage(user, menu)
  const scan = await within(page).findByRole("region", { name: "스캔" })
  return { api, user, page, scan }
}

const advancedLine = (scope: HTMLElement) => within(scope).getByRole("button", { name: /^고급 설정/ })

describe("고급 설정 — 변경됨 배지", () => {
  it("T-ui-settings-10 [Happy] a value different from the default shows 변경됨 on the collapsed line", async () => {
    // Arrange + Act
    const { scan } = await setup("관리 폴더", { maxConcurrentScans: 5 })
    // Assert
    await waitFor(() => expect(within(advancedLine(scan)).getByText("변경됨")).toBeInTheDocument())
    expect(advancedLine(scan)).toHaveAttribute("aria-expanded", "false")
  })

  it("T-ui-settings-11 [Boundary] a value equal to the default shows no badge once the defaults have loaded", async () => {
    // Arrange: 기본값 조회를 감시한다
    let spy: ReturnType<typeof vi.spyOn> | undefined
    const { scan } = await setup("관리 폴더", {}, (api) => {
      spy = vi.spyOn(api, "getSettingsDefaults")
    })
    // Act: 조회가 끝날 때까지 기다린다
    await waitFor(() => expect(spy).toHaveBeenCalled())
    await spy?.mock.results[0].value
    await new Promise((resolve) => setTimeout(resolve, 0))
    // Assert
    expect(advancedLine(scan)).toBeInTheDocument()
    expect(within(scan).queryByText("변경됨")).not.toBeInTheDocument()
  })

  it("T-ui-settings-12 [Happy] setting the value back to the default makes the badge disappear", async () => {
    // Arrange
    const { user, scan } = await setup("관리 폴더", { maxConcurrentScans: 5 })
    await waitFor(() => expect(within(advancedLine(scan)).getByText("변경됨")).toBeInTheDocument())
    await expandAdvanced(user, scan)
    const field = within(scan).getByLabelText("동시 스캔 수 (최대)")
    // Act
    await user.clear(field)
    await user.type(field, "3")
    await user.tab()
    // Assert
    await waitFor(() => expect(within(scan).queryByText("변경됨")).not.toBeInTheDocument())
  })

  it("T-ui-settings-13 [External] when the defaults query fails there is no badge and no error UI", async () => {
    // Arrange: 값은 기본과 다르지만 기본값을 알 수 없다
    const failing = vi.fn(() => Promise.reject({ code: "internal", message: "boom" }))
    const { page, scan } = await setup("관리 폴더", { maxConcurrentScans: 5 }, (api) => {
      api.getSettingsDefaults = failing
    })
    // Act
    await waitFor(() => expect(failing).toHaveBeenCalled())
    // Assert
    expect(within(scan).queryByText("변경됨")).not.toBeInTheDocument()
    expect(within(page).queryByRole("alert")).not.toBeInTheDocument()
    expect(advancedLine(scan)).toBeInTheDocument()
  })

  it("T-ui-settings-14 [Business rule] the external-AI schedule is compared with the AI defaults (not the app defaults)", async () => {
    // Arrange: 예약 실행을 켠다(기본은 꺼짐)
    stubLayout()
    Element.prototype.hasPointerCapture ??= () => false
    Element.prototype.scrollIntoView ??= () => undefined
    const api = createMockApi({ count: 20 })
    await api.updateAiSettings({ schedule: { enabled: true, startHour: 1, endHour: 5 } })
    const user = userEvent.setup()
    renderApp(api)
    const page = await openSettingsPage(user, "외부 AI")
    // Act
    const auto = await within(page).findByRole("region", { name: "자동 분석" })
    // Assert
    await waitFor(() => expect(within(advancedLine(auto)).getByText("변경됨")).toBeInTheDocument())
    expect(within(advancedLine(auto)).getByText("예약 실행", { exact: false })).toBeInTheDocument()
  })
})
