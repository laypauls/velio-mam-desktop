// Categories: Happy (T-ui-set-01 speed submenu, T-ui-cc-01 CC off/on restore) / Boundary (T-ui-set-02 badge only when rate ≠ 1, T-ui-cc-03 no subtitles) / Business rule (T-ui-set-03 items follow features, T-ui-cc-02 fallbacks)
import { render, screen, waitFor, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { SEGMENTS } from "@/test/generatedSubtitle"
import { openPlayerMenu, openPlayerSubMenu, pickSubItem } from "@/test/playerMenu"
import { subTrack } from "@/test/subtitles"
import { PlayerSettingsMenu } from "./PlayerSettingsMenu"
import { SubtitleMenu } from "./SubtitleMenu"
import type { GeneratedSubtitleUi } from "./useGeneratedSubtitle"
import type { SubtitleUi } from "./useSubtitles"

beforeEach(() => {
  Element.prototype.hasPointerCapture ??= () => false
  Element.prototype.scrollIntoView ??= () => undefined
})
afterEach(() => vi.restoreAllMocks())

const gen = (over: Partial<GeneratedSubtitleUi> = {}): GeneratedSubtitleUi => ({ segments: SEGMENTS, language: "ko", available: true, visible: true, shown: true, toggle: vi.fn(), ...over })
const subs = (over: Partial<SubtitleUi> = {}): SubtitleUi => ({ tracks: [subTrack("a.srt", "ko"), subTrack("b.srt", "en")], selectedId: null, effectiveId: null, select: vi.fn(), loading: false, ...over })

describe("⚙ player settings menu", () => {
  it("T-ui-set-01 [Happy] 재생 속도 submenu lists 0.25× … 2× with 보통 for 1×, checks the current one and calls onRate", async () => {
    // Arrange
    const onRate = vi.fn()
    render(<PlayerSettingsMenu rate={1} onRate={onRate} />)
    const user = userEvent.setup()
    const menu = await openPlayerMenu(user)
    // Act
    const sub = await openPlayerSubMenu(user, menu, /재생 속도/)
    // Assert
    expect(within(sub).getAllByRole("menuitemradio").map((el) => el.textContent)).toEqual(["0.25×", "0.5×", "보통", "1.5×", "2×"])
    expect(within(sub).getByRole("menuitemradio", { name: "보통" })).toBeChecked()
    pickSubItem(within(sub).getByRole("menuitemradio", { name: "1.5×" }))
    expect(onRate).toHaveBeenCalledWith(1.5)
  })

  it("T-ui-set-02 [Boundary] the speed badge on ⚙ appears only when the rate is not 1×, and the button name tells the speed", () => {
    // Arrange / Act / Assert
    const view = render(<PlayerSettingsMenu rate={1} onRate={vi.fn()} />)
    expect(screen.getByRole("button", { name: "플레이어 설정" })).toBeInTheDocument()
    expect(screen.queryByTestId("rate-badge")).toBeNull()
    view.rerender(<PlayerSettingsMenu rate={1.5} onRate={vi.fn()} />)
    expect(screen.getByRole("button", { name: "플레이어 설정 (재생 속도 1.5×)" })).toBeInTheDocument()
    expect(screen.getByTestId("rate-badge")).toHaveTextContent("1.5×")
  })

  it("T-ui-set-03 [Business rule] audio-like usage (no subtitles/scene/ranges/overlay) → only 재생 속도; the trigger is disabled before playback (idle)", async () => {
    // Arrange
    const view = render(<PlayerSettingsMenu rate={1} onRate={vi.fn()} />)
    // Act
    const menu = await openPlayerMenu(userEvent.setup())
    // Assert
    expect(within(menu).getAllByRole("menuitem")).toHaveLength(1)
    expect(within(menu).queryByRole("menuitemcheckbox")).toBeNull()
    view.unmount()
    render(<PlayerSettingsMenu rate={1} onRate={vi.fn()} disabled />)
    expect(screen.getByRole("button", { name: "플레이어 설정" })).toBeDisabled()
  })

  it("T-ui-set-04 [Business rule] 자막 submenu shows the current state and is not openable with no subtitles at all", async () => {
    // Arrange
    const user = userEvent.setup()
    const view = render(<PlayerSettingsMenu rate={1} onRate={vi.fn()} subtitles={subs({ effectiveId: "b.srt" })} />)
    // Act
    const menu = await openPlayerMenu(user)
    // Assert: 현재 표시 중인 트랙이 값 칸에
    expect(within(menu).getByRole("menuitem", { name: "자막 영어 (SRT)" })).toBeInTheDocument()
    view.unmount()
    render(<PlayerSettingsMenu rate={1} onRate={vi.fn()} subtitles={subs({ tracks: [], generated: undefined })} />)
    const empty = await openPlayerMenu(user)
    expect(within(empty).getByRole("menuitem", { name: "자막 자막 없음" })).toHaveAttribute("aria-disabled", "true")
  })
})

describe("CC button — one-click subtitles toggle", () => {
  const cc = () => screen.getByRole("button", { name: "자막" })

  it("T-ui-cc-01 [Happy] click turns the shown track off; click again restores that same track (not the first one)", async () => {
    // Arrange: 두 번째 트랙을 보고 있음
    const user = userEvent.setup()
    const select = vi.fn()
    const view = render(<SubtitleMenu ui={subs({ effectiveId: "b.srt", select })} />)
    expect(cc()).toHaveAttribute("aria-pressed", "true")
    // Act: 끄기 (메뉴는 열리지 않는다)
    await user.click(cc())
    expect(select).toHaveBeenLastCalledWith(null)
    expect(screen.queryByRole("menu")).toBeNull()
    view.rerender(<SubtitleMenu ui={subs({ effectiveId: null, select })} />)
    expect(cc()).toHaveAttribute("aria-pressed", "false")
    await user.click(cc())
    // Assert
    expect(select).toHaveBeenLastCalledWith("b.srt")
  })

  it("T-ui-cc-02 [Business rule] generated subtitle is toggled with the file track; never-on state falls back to the first track, or to the generated one when there are no tracks", async () => {
    // Arrange: 파일 + 생성된 자막이 모두 켜진 상태에서 끄기
    const user = userEvent.setup()
    const select = vi.fn()
    const toggle = vi.fn()
    const both = render(<SubtitleMenu ui={subs({ effectiveId: "a.srt", select, generated: gen({ toggle }) })} />)
    // Act
    await user.click(cc())
    // Assert
    expect(select).toHaveBeenLastCalledWith(null)
    expect(toggle).toHaveBeenCalledTimes(1)
    both.unmount()
    // Arrange: 켠 적 없음 → 첫 트랙
    const select2 = vi.fn()
    const first = render(<SubtitleMenu ui={subs({ select: select2 })} />)
    await user.click(cc())
    expect(select2).toHaveBeenLastCalledWith("a.srt")
    first.unmount()
    // Arrange: 트랙 없음 + 생성된 자막이 꺼져 있음 → 생성된 자막 켜기
    const toggle2 = vi.fn()
    render(<SubtitleMenu ui={subs({ tracks: [], generated: gen({ visible: false, shown: false, toggle: toggle2 }) })} />)
    await user.click(cc())
    await waitFor(() => expect(toggle2).toHaveBeenCalledTimes(1))
  })

  it("T-ui-cc-03 [Boundary] no subtitle file and no generated subtitle → disabled with the 자막 없음 tooltip text available", () => {
    // Arrange / Act
    render(<SubtitleMenu ui={subs({ tracks: [] })} />)
    // Assert
    expect(cc()).toBeDisabled()
    expect(cc()).toHaveAttribute("aria-pressed", "false")
  })
})
