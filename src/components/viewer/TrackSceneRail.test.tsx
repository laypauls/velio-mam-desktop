// Categories: Business rule (T-ui-scene-08a rail breaks, 08c ticks fallback keeps hover) / Boundary (T-ui-scene-08b 6px threshold, 08d cuts at the very ends)
import { fireEvent, screen, waitFor, within } from "@testing-library/react"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { auto, mountScenePlayer, sceneCuts, user } from "@/test/scene"

vi.mock("sonner", () => ({ toast: { error: vi.fn(), warning: vi.fn(), info: vi.fn(), success: vi.fn() } }))

beforeEach(() => {
  Element.prototype.hasPointerCapture ??= () => false
  Element.prototype.scrollIntoView ??= () => undefined
})
afterEach(() => {
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

/** 트랙 1000px · 길이 100초 → 1px = 100ms */
async function mount(cuts: ReturnType<typeof auto>[]) {
  const m = await mountScenePlayer({ scene: sceneCuts(1, cuts) })
  const bar = await screen.findByTestId("player-track")
  await screen.findByRole("group", { name: /현재 장면/ })
  return { ...m, bar }
}
const railStyle = (bar: HTMLElement) => within(bar).getByTestId("track-rail").getAttribute("style") ?? ""

describe("scene boundaries on the seek rail", () => {
  it("T-ui-scene-08a [Business rule] spaced cuts break the rail at each cut (one gradient mask, no triangles)", async () => {
    // Arrange / Act
    const { bar } = await mount([auto(10_000), user(20_000), auto(50_000)])
    // Assert
    expect(bar).toHaveAttribute("data-cut-style", "rail")
    expect(within(bar).queryByTestId("scene-cut-layer")).toBeNull()
    const style = railStyle(bar)
    for (const pct of ["10%", "20%", "50%"]) expect(style).toContain(`calc(${pct} - 1px)`)
  })

  it("T-ui-scene-08b [Boundary] adjacent cuts exactly 6px apart still break the rail; 5px apart switch to triangle ticks (no mask)", async () => {
    // Arrange / Act: 600ms = 6px
    const six = await mount([auto(10_000), auto(10_600)])
    // Assert
    expect(six.bar).toHaveAttribute("data-cut-style", "rail")
    six.view.unmount()
    // Arrange / Act: 500ms = 5px
    const five = await mount([auto(10_000), auto(10_500)])
    // Assert
    expect(five.bar).toHaveAttribute("data-cut-style", "ticks")
    expect(within(five.bar).getByTestId("scene-cut-layer")).toBeInTheDocument()
    expect(railStyle(five.bar)).not.toContain("mask")
  })

  it("T-ui-scene-08c [Business rule] in the ticks fallback the hover tooltip and the nearest-cut hit test still work, and one dense pair anywhere switches the whole rail", async () => {
    // Arrange: 20.000/20.300s 는 3px 간격 — 나머지 컷이 멀어도 레일 전체가 삼각형 모드
    const { bar } = await mount([auto(10_000), auto(20_000), auto(20_300), auto(80_000)])
    // Act
    fireEvent.pointerMove(bar, { clientX: 800, buttons: 0 })
    // Assert
    expect(bar).toHaveAttribute("data-cut-style", "ticks")
    expect(await screen.findByRole("tooltip")).toHaveTextContent("장면전환 01:20.000 (자동)")
  })

  it("T-ui-scene-08d [Boundary] cuts at 0 or at the very end make no gap (nothing to break) but the rail stays in rail mode", async () => {
    // Arrange / Act
    const { bar } = await mount([auto(0), auto(100_000)])
    // Assert
    await waitFor(() => expect(bar).toHaveAttribute("data-cut-style", "rail"))
    expect(railStyle(bar)).not.toContain("mask")
  })
})
