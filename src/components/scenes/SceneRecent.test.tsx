// Categories: Happy (T-ui-moment-11 recent persisted via settings) / Boundary (T-ui-moment-11b max 8, dedupe, trim) / Validation (T-ui-moment-11c settings validation)
import { screen, waitFor, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { afterEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { pushRecent } from "@/hooks/useSceneRecent"
import { useScenesStore } from "@/stores/scenes"
import { rejection } from "@/test/ai-helpers"
import { renderApp, stubLayout } from "@/test/layout"
import { sceneFixture } from "@/test/scenes"

afterEach(() => {
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

const sceneButton = () => within(screen.getByRole("navigation", { name: "주 메뉴" })).getByRole("button", { name: "장면 검색" })

async function open(recent: string[] = []) {
  stubLayout({ width: 1600 })
  const fx = await sceneFixture()
  if (recent.length) await fx.api.updateSettings({ sceneRecentSearches: recent })
  const user = userEvent.setup()
  renderApp(fx.api)
  await screen.findByRole("listbox", { name: "미디어 목록" })
  await user.click(sceneButton())
  const box = await screen.findByRole("searchbox", { name: "장면 검색" })
  return { ...fx, user, box }
}

describe("recent scene searches", () => {
  it("T-ui-moment-11 [Happy] Enter saves the query to the sceneRecentSearches setting (newest first); typing alone only searches after the debounce; a recent item re-runs it; clear empties it", async () => {
    // Arrange
    const { api, user, box } = await open()
    // Act 1: 디바운스만 — 검색은 하지만 최근 검색에는 남기지 않는다
    await user.type(box, "삭감")
    await waitFor(() => expect(useScenesStore.getState().query).toBe("삭감"))
    expect((await api.getSettings()).sceneRecentSearches).toEqual([])
    // Act 2: Enter
    await user.type(box, "{Enter}")
    await waitFor(async () => expect((await api.getSettings()).sceneRecentSearches).toEqual(["삭감"]))
    await user.clear(box)
    await user.type(box, "예산{Enter}")
    // Assert
    await waitFor(async () => expect((await api.getSettings()).sceneRecentSearches).toEqual(["예산", "삭감"]))
    const recent = await screen.findByRole("list", { name: "최근 장면 검색" })
    expect(within(recent).getAllByRole("button").map((b) => b.textContent)).toEqual(["예산", "삭감"])
    // Act 3: 최근 항목 → 그 검색어로
    await user.click(within(recent).getByRole("button", { name: "삭감" }))
    expect(useScenesStore.getState().query).toBe("삭감")
    await waitFor(() => expect(box).toHaveValue("삭감"))
    // Act 4: 지우기
    await user.click(screen.getByRole("button", { name: "지우기" }))
    await waitFor(async () => expect((await api.getSettings()).sceneRecentSearches).toEqual([]))
    expect(await screen.findByText("최근 검색이 없습니다.")).toBeInTheDocument()
  })

  it("T-ui-moment-11b [Boundary] pushRecent trims, ignores blanks, de-duplicates to the front and keeps at most 8", () => {
    expect(pushRecent(["b", "a"], "  a  ")).toEqual(["a", "b"])
    expect(pushRecent(["b"], "   ")).toEqual(["b"])
    const full = ["1", "2", "3", "4", "5", "6", "7", "8"]
    expect(pushRecent(full, "9")).toEqual(["9", "1", "2", "3", "4", "5", "6", "7"])
    expect(pushRecent(full, "8")).toEqual(["8", "1", "2", "3", "4", "5", "6", "7"])
  })

  it("T-ui-moment-11c [Validation] the settings reject more than 8 entries or blank entries (invalid_input) and keep the old value", async () => {
    // Arrange
    const { api } = await open(["keep"])
    // Act + Assert
    expect(await rejection(api.updateSettings({ sceneRecentSearches: Array.from({ length: 9 }, (_, i) => `q${i}`) }))).toMatchObject({ code: "invalid_input" })
    expect(await rejection(api.updateSettings({ sceneRecentSearches: ["  "] }))).toMatchObject({ code: "invalid_input" })
    expect((await api.getSettings()).sceneRecentSearches).toEqual(["keep"])
  })
})
