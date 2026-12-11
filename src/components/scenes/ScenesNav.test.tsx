// Categories: Happy (T-ui-moment-01 rail switch, 03 separate queries) / Business rule (T-ui-moment-02 settings round trip, 06 Ctrl+Shift+F) / Validation (T-ui-moment-06 layer + user shortcut yield)
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { afterEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import type { SettingsPatch } from "@/lib/ipc-contract"
import { isReservedShortcut } from "@/lib/shortcut"
import { useProtectStore, useSearchStore, useViewStore } from "@/stores"
import { useScenesStore } from "@/stores/scenes"
import { renderApp, stubLayout } from "@/test/layout"
import { sceneFixture } from "@/test/scenes"

afterEach(() => {
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
  document.querySelectorAll("[data-test-layer]").forEach((n) => n.remove())
})

const rail = () => screen.getByRole("navigation", { name: "주 메뉴" })
const railButton = (name: string) => within(rail()).getByRole("button", { name })
const sceneButton = () => railButton("장면 검색")
const library = () => screen.queryByRole("listbox", { name: "미디어 목록" })

async function setup(settings: SettingsPatch = {}) {
  stubLayout({ width: 1600 })
  const fx = await sceneFixture()
  await fx.api.updateSettings(settings)
  const user = userEvent.setup()
  renderApp(fx.api)
  const list = await screen.findByRole("listbox", { name: "미디어 목록" })
  return { ...fx, user, list }
}

describe("scene search screen switching", () => {
  it("T-ui-moment-01 [Happy] the rail button toggles the scene screen (aria-pressed) and the library keeps its query, view and scroll when coming back", async () => {
    // Arrange
    const { user, list, api } = await setup()
    const first = (await api.searchAssets({ query: "", filters: useSearchStore.getState().filters, sort: useSearchStore.getState().sort, limit: 1, cursor: null })).items[0]
    act(() => useSearchStore.getState().setQuery(first.fileName))
    await waitFor(() => expect(within(screen.getByRole("listbox", { name: "미디어 목록" })).getAllByRole("option").length).toBeGreaterThan(0))
    list.scrollTop = 120
    expect(sceneButton()).toHaveAttribute("aria-pressed", "false")
    // Act
    await user.click(sceneButton())
    // Assert: 장면 화면 — 라이브러리는 마운트된 채 가려진다
    expect(await screen.findByTestId("scenes-page")).toBeInTheDocument()
    expect(sceneButton()).toHaveAttribute("aria-pressed", "true")
    expect(library()).toBeNull()
    expect(list.isConnected).toBe(true)
    // Act: 다시 누르면 라이브러리
    await user.click(sceneButton())
    // Assert
    expect(sceneButton()).toHaveAttribute("aria-pressed", "false")
    expect(screen.queryByTestId("scenes-page")).toBeNull()
    expect(library()).toBe(list)
    expect(list.scrollTop).toBe(120)
    expect(useSearchStore.getState().query).toBe(first.fileName)
  })

  it("T-ui-moment-02 [Business rule] scenes → settings → close returns to scenes; a section button from scenes returns to the library", async () => {
    // Arrange
    const { user } = await setup()
    await user.click(sceneButton())
    await screen.findByTestId("scenes-page")
    // Act: 설정 열기
    await user.click(railButton("설정"))
    // Assert: 설정이 위에, 장면 화면은 가려진다 (활성 표시는 설정만)
    expect(useProtectStore.getState().settingsOpen).toBe(true)
    expect(sceneButton()).toHaveAttribute("aria-pressed", "false")
    expect(screen.queryByRole("searchbox", { name: "장면 검색" })).toBeNull()
    // Act: 설정 닫기
    await user.click(railButton("설정"))
    // Assert
    expect(useViewStore.getState().screen).toBe("scenes")
    expect(sceneButton()).toHaveAttribute("aria-pressed", "true")
    expect(await screen.findByRole("searchbox", { name: "장면 검색" })).toBeInTheDocument()
    // Act: 섹션 버튼
    await user.click(railButton("컬렉션"))
    // Assert
    expect(useViewStore.getState().screen).toBe("library")
    expect(useViewStore.getState().sidebarTab).toBe("collections")
    expect(sceneButton()).toHaveAttribute("aria-pressed", "false")
    expect(railButton("컬렉션")).toHaveAttribute("aria-expanded", "true")
    expect(await screen.findByRole("listbox", { name: "미디어 목록" })).toBeInTheDocument()
  })

  it("T-ui-moment-03 [Business rule] the scene query and the library query never mix", async () => {
    // Arrange
    const { user } = await setup()
    await user.click(sceneButton())
    // Act
    const box = await screen.findByRole("searchbox", { name: "장면 검색" })
    await user.type(box, "예산{Enter}")
    // Assert
    await waitFor(() => expect(useScenesStore.getState().query).toBe("예산"))
    expect(useSearchStore.getState().query).toBe("")
    // Act: 라이브러리로 — 장면 검색어는 라이브러리에 새지 않고 장면 상태에 남는다
    await user.click(sceneButton())
    expect(useSearchStore.getState().query).toBe("")
    expect(useScenesStore.getState().query).toBe("예산")
    expect(await screen.findByRole("combobox", { name: /검색/ })).toHaveValue("")
  })
})

describe("scene visual search roadmap label", () => {
  it("T-ui-moment-19 [Business rule] the start card and the sidebar both mark visual search as a roadmap item (no 'later stage' wording), and its source checkbox stays disabled", async () => {
    // Arrange
    const { user } = await setup()
    // Act
    await user.click(sceneButton())
    const page = await screen.findByTestId("scenes-page")
    const sidebar = await screen.findByRole("navigation", { name: "장면 검색" })
    // Assert: 시작 화면 "화면" 카드 + 사이드바 항목 모두 로드맵 표시
    expect(screen.getAllByText("로드맵")).toHaveLength(2)
    expect(within(sidebar).getByText("로드맵")).toBeInTheDocument()
    expect(within(page).getByText("화면에 나온 모습으로 장면을 찾습니다.")).toBeInTheDocument()
    // Assert: "이후 단계" 안내 문구는 어디에도 없다
    expect(screen.queryByText(/이후 단계/)).toBeNull()
    // Assert: 화면 (장면) 체크박스는 비활성(미선택), 말한 내용은 그대로
    expect(within(sidebar).getByRole("checkbox", { name: "화면 (장면)" })).toBeDisabled()
    expect(within(sidebar).getByRole("checkbox", { name: "화면 (장면)" })).not.toBeChecked()
    expect(within(sidebar).getByRole("checkbox", { name: /말한 내용/ })).toBeChecked()
  })
})

const ctrlShiftF = () => fireEvent.keyDown(document.body, { key: "F", code: "KeyF", ctrlKey: true, shiftKey: true })

describe("Ctrl+Shift+F", () => {
  it("T-ui-moment-06 [Happy] switches to the scene screen and focuses the search box — also from settings", async () => {
    // Arrange
    const { user } = await setup()
    // Act
    ctrlShiftF()
    // Assert
    const box = await screen.findByRole("searchbox", { name: "장면 검색" })
    await waitFor(() => expect(box).toHaveFocus())
    expect(useViewStore.getState().screen).toBe("scenes")
    // Act: 설정 위에서도
    await user.click(railButton("설정"))
    expect(useProtectStore.getState().settingsOpen).toBe(true)
    ctrlShiftF()
    // Assert
    await waitFor(() => expect(useProtectStore.getState().settingsOpen).toBe(false))
    await waitFor(() => expect(screen.getByRole("searchbox", { name: "장면 검색" })).toHaveFocus())
  })

  it("T-ui-moment-06b [Validation] an open dialog swallows it; a saved user shortcut with the same combination wins", async () => {
    // Arrange: 열린 대화상자
    await setup()
    const layer = document.createElement("div")
    layer.setAttribute("role", "dialog")
    layer.setAttribute("data-test-layer", "")
    document.body.append(layer)
    // Act
    ctrlShiftF()
    // Assert
    expect(useViewStore.getState().screen).toBe("library")
    layer.remove()
  })

  it("T-ui-moment-06c [Business rule] a user-saved hide shortcut equal to Ctrl+Shift+F wins (the scene screen does not open)", async () => {
    // Arrange: 사용자가 이미 같은 조합을 숨기기 단축키로 저장해 둔 설정
    const { api } = await setup({ hideShortcut: "Ctrl+Shift+F" })
    const hide = vi.spyOn(api, "hideMainWindow").mockResolvedValue(undefined)
    // Act
    ctrlShiftF()
    // Assert
    await waitFor(() => expect(hide).toHaveBeenCalled())
    expect(useViewStore.getState().screen).toBe("library")
  })

  it("T-ui-moment-06d [Validation] the combination is reserved so it cannot be assigned to another shortcut", () => {
    expect(isReservedShortcut("Ctrl+Shift+F")).toBe(true)
    expect(isReservedShortcut("Ctrl+Shift+G")).toBe(false)
  })
})
