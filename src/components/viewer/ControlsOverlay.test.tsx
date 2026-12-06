// Categories: Business rule, gate ON (T-ui-ovl-10 idle hide, 11 menu open keeps, 12 paused keeps, 14 mouse wakes, 15 ⚙ toggle saves) / Business rule, gate OFF (T-ui-ovl-13 fixed by default, 16 audio, 17 poster)
import { act, fireEvent, screen, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { FULLSCREEN_IDLE_MS } from "./useFullscreenIdle"
import { useViewStore } from "@/stores"
import { openPlayerMenu } from "@/test/playerMenu"
import { advance, fakeTimers, mountHtmlPlayer, renderHtmlPlayer } from "@/test/ranges"

beforeEach(() => {
  Element.prototype.hasPointerCapture ??= () => false
  Element.prototype.scrollIntoView ??= () => undefined
})
afterEach(() => {
  vi.useRealTimers()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

const ON = { playerControlsOverlay: true }
/** 컨트롤 바 — 오버레이로 보이는 동안만 `data-overlay-visible="true"` */
const bar = () => {
  const el = document.querySelector<HTMLElement>("[data-player-controls]")
  if (!el) throw new Error("controls not found")
  return el
}
/** 재생 시작을 알린다 (요소 재생 상태 + play 이벤트) */
function startPlaying(t: Awaited<ReturnType<typeof mountHtmlPlayer>>) {
  t.media.state.paused = false
  act(() => void t.el.dispatchEvent(new Event("play")))
}

describe("controls overlay (setting ON, video)", () => {
  it("T-ui-ovl-10 [Business rule, gate ON] visible while paused; while playing it hides after the idle time without mouse movement", async () => {
    // Arrange
    const t = await mountHtmlPlayer({ settings: ON })
    expect(bar()).toHaveAttribute("data-overlay-visible", "true")
    fakeTimers()
    // Act
    startPlaying(t)
    await advance(FULLSCREEN_IDLE_MS - 100)
    // Assert
    expect(bar()).toHaveAttribute("data-overlay-visible", "true")
    await advance(200)
    expect(bar()).not.toHaveAttribute("data-overlay-visible")
  })

  it("T-ui-ovl-11 [Business rule, gate ON] an open ⚙ menu keeps the controls visible while playing", async () => {
    // Arrange
    const t = await mountHtmlPlayer({ settings: ON })
    const menu = await openPlayerMenu(userEvent.setup())
    fakeTimers()
    // Act
    startPlaying(t)
    await advance(FULLSCREEN_IDLE_MS * 3)
    // Assert
    expect(menu).toBeInTheDocument()
    expect(bar()).toHaveAttribute("data-overlay-visible", "true")
  })

  it("T-ui-ovl-12 [Business rule, gate ON] paused stays visible no matter how long the mouse is still; pausing again after a hide brings it back", async () => {
    // Arrange
    const t = await mountHtmlPlayer({ settings: ON })
    fakeTimers()
    await advance(FULLSCREEN_IDLE_MS * 4)
    expect(bar()).toHaveAttribute("data-overlay-visible", "true")
    // Act: 재생 → 숨김 → 일시정지
    startPlaying(t)
    await advance(FULLSCREEN_IDLE_MS + 100)
    expect(bar()).not.toHaveAttribute("data-overlay-visible")
    t.media.state.paused = true
    act(() => void t.el.dispatchEvent(new Event("pause")))
    // Assert
    expect(bar()).toHaveAttribute("data-overlay-visible", "true")
  })

  it("T-ui-ovl-14 [Business rule, gate ON] mouse movement shows the hidden controls again and restarts the idle timer", async () => {
    // Arrange
    const t = await mountHtmlPlayer({ settings: ON })
    fakeTimers()
    startPlaying(t)
    await advance(FULLSCREEN_IDLE_MS + 100)
    expect(bar()).not.toHaveAttribute("data-overlay-visible")
    // Act
    act(() => void fireEvent.mouseMove(document.body))
    // Assert
    expect(bar()).toHaveAttribute("data-overlay-visible", "true")
    await advance(FULLSCREEN_IDLE_MS + 100)
    expect(bar()).not.toHaveAttribute("data-overlay-visible")
  })

  it("T-ui-ovl-15 [Happy, gate ON] the ⚙ menu has the overlay checkbox; clicking it saves the setting and the bar becomes an overlay", async () => {
    // Arrange
    let update: ReturnType<typeof vi.spyOn> | null = null
    await mountHtmlPlayer({ setup: (api) => void (update = vi.spyOn(api, "updateSettings")) })
    expect(bar()).not.toHaveAttribute("data-overlay-visible")
    const menu = await openPlayerMenu(userEvent.setup())
    const item = within(menu).getByRole("menuitemcheckbox", { name: "영상 위에 컨트롤 표시" })
    expect(item).not.toBeChecked()
    // Act
    await userEvent.setup().click(item)
    // Assert
    await vi.waitFor(() => expect(bar()).toHaveAttribute("data-overlay-visible", "true"))
    expect(update).toHaveBeenCalledWith({ playerControlsOverlay: true })
  })
})

describe("fullscreen controls are an overlay too", () => {
  afterEach(() => act(() => useViewStore.setState({ fullscreen: false })))

  it("T-ui-ovl-18 [Business rule, gate ON] fullscreen sets data-overlay-visible even with the overlay setting off (so notices/subtitles dodge); leaving fullscreen clears it", async () => {
    // Arrange: 고정 배치(설정 꺼짐) — 전체화면이 아니면 속성이 없다 (jsdom 은 :has 레이아웃을 계산하지 않아 속성 계약까지만 확인)
    await mountHtmlPlayer()
    expect(bar()).not.toHaveAttribute("data-overlay-visible")
    // Act
    act(() => useViewStore.setState({ fullscreen: true }))
    // Assert
    expect(bar()).toHaveAttribute("data-overlay-visible", "true")
    // Act
    act(() => useViewStore.setState({ fullscreen: false }))
    // Assert
    expect(bar()).not.toHaveAttribute("data-overlay-visible")
  })
})

describe("controls stay fixed", () => {
  it("T-ui-ovl-13 [Business rule, gate OFF] default setting: never an overlay and never hidden while playing", async () => {
    // Arrange
    const t = await mountHtmlPlayer()
    fakeTimers()
    // Act
    startPlaying(t)
    await advance(FULLSCREEN_IDLE_MS * 3)
    // Assert
    expect(bar()).not.toHaveAttribute("data-overlay-visible")
    expect(screen.getByRole("button", { name: "일시정지" })).toBeVisible()
  })

  it("T-ui-ovl-16 [Business rule, gate ON] audio is always fixed — not an overlay, and no overlay checkbox in the ⚙ menu", async () => {
    // Arrange
    await mountHtmlPlayer({ settings: ON, detail: { mediaType: "audio", fileName: "a.mp3" } })
    // Act
    const menu = await openPlayerMenu(userEvent.setup())
    // Assert
    expect(bar()).not.toHaveAttribute("data-overlay-visible")
    expect(within(menu).queryByRole("menuitemcheckbox", { name: "영상 위에 컨트롤 표시" })).not.toBeInTheDocument()
    expect(within(menu).getByRole("menuitem", { name: /재생 속도/ })).toBeInTheDocument()
  })

  it("T-ui-ovl-17 [Business rule, gate ON] the pre-play poster keeps the fixed bar even when the setting is on", async () => {
    // Arrange / Act
    await renderHtmlPlayer({ settings: { ...ON, mediaOpenAutoplay: false } })
    await screen.findByTestId("video-poster")
    // Assert
    expect(bar()).not.toHaveAttribute("data-overlay-visible")
  })
})
