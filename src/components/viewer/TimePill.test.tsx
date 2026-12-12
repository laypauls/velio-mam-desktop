// Categories: Happy (T-ui-time-01 elapsed ↔ remaining, 02 scene number + nav) / Boundary (T-ui-time-03 no cuts, past the end)
import { fireEvent, render, screen } from "@testing-library/react"
import { describe, expect, it, vi } from "vitest"
import "@/i18n"
import type { SceneCut } from "@/lib/ipc-contract"
import { TimePill } from "./TimePill"
import type { SceneUi } from "./useSceneController"

const cuts = (...ms: number[]): SceneCut[] => ms.map((m) => ({ ms: m, source: "auto" as const }))
function sceneUi(list: readonly SceneCut[], over: Partial<SceneUi> = {}): SceneUi {
  return {
    cuts: list,
    state: list.length > 0 ? "done" : "none",
    sensitivity: "medium",
    error: null,
    durationMs: 100_000,
    visible: true,
    extractButton: true,
    defaultSensitivity: "medium",
    canExtract: false,
    toggleVisible: vi.fn(),
    move: vi.fn(),
    canMovePrev: true,
    canMoveNext: true,
    extract: vi.fn(),
    goTo: vi.fn(),
    remove: vi.fn(),
    redetectOpen: false,
    setRedetectOpen: vi.fn(),
    redetect: vi.fn(),
    clearAutoOpen: false,
    setClearAutoOpen: vi.fn(),
    confirmClearAuto: vi.fn(),
    ...over,
  }
}

describe("TimePill", () => {
  it("T-ui-time-01 [Happy] shows 현재 / 전체; clicking switches to 남은 시간 (-mm:ss) and back, and the accessible name follows", () => {
    // Arrange
    render(<TimePill currentSec={812} totalSec={2426} />)
    const pill = screen.getByRole("button", { name: "13:32 / 40:26" })
    expect(pill).toHaveTextContent("13:32 / 40:26")
    // Act
    fireEvent.click(pill)
    // Assert
    const remaining = screen.getByRole("button", { name: "26:54 남음 / 40:26" })
    expect(remaining).toHaveTextContent("-26:54 / 40:26")
    fireEvent.click(remaining)
    expect(screen.getByRole("button", { name: "13:32 / 40:26" })).toBeInTheDocument()
  })

  it("T-ui-time-02 [Happy] with cuts it shows the current scene number between ‹ ›, which call move(-1)/move(+1)", () => {
    // Arrange: 컷 3개(10/20/30초) · 25초 → 장면 3 / 4
    const ui = sceneUi(cuts(10_000, 20_000, 30_000))
    render(<TimePill currentSec={25} totalSec={100} scene={ui} />)
    // Act
    fireEvent.click(screen.getByRole("button", { name: "이전 장면" }))
    fireEvent.click(screen.getByRole("button", { name: "다음 장면" }))
    // Assert
    expect(screen.getByRole("group", { name: "현재 장면 3 / 4" })).toHaveTextContent("장면 3")
    expect(ui.move).toHaveBeenNthCalledWith(1, -1)
    expect(ui.move).toHaveBeenNthCalledWith(2, 1)
  })

  it("T-ui-time-03 [Boundary] no cuts → no scene group; prev/next are disabled at the first/last cut; remaining time never goes negative past the end", () => {
    // Arrange / Act: 컷 없음
    const none = render(<TimePill currentSec={0} totalSec={100} scene={sceneUi([])} />)
    // Assert
    expect(screen.queryByRole("group")).toBeNull()
    none.unmount()
    // Arrange / Act: 앞뒤에 컷이 없음 + 끝을 넘은 위치
    render(<TimePill currentSec={101} totalSec={100} scene={sceneUi(cuts(10_000), { canMovePrev: true, canMoveNext: false })} />)
    fireEvent.click(screen.getByRole("button", { name: /\/ 1:40$/ }))
    // Assert
    expect(screen.getByRole("button", { name: "다음 장면" })).toBeDisabled()
    expect(screen.getByRole("button", { name: /남음/ })).toHaveTextContent("0:00 / 1:40")
  })
})
