// Categories: Happy (T-ui-track-20 sceneIndexAt, 22 mask) / Boundary (T-ui-track-21 density threshold, empty/out-of-range)
import { describe, expect, it } from "vitest"
import type { SceneCut } from "@/lib/ipc-contract"
import { cutsAreDense, railBreakMask, sceneIndexAt } from "./sceneLayer"

const auto = (ms: number): SceneCut => ({ ms, source: "auto" })

describe("sceneIndexAt", () => {
  it("T-ui-track-20 [Happy] scene number = cuts at or before the position + 1 (no cuts → scene 1)", () => {
    // Arrange
    const cuts = [auto(10_000), auto(20_000), auto(30_000)]
    // Act / Assert
    expect(sceneIndexAt([], 5_000)).toBe(1)
    expect(sceneIndexAt(cuts, 0)).toBe(1)
    expect(sceneIndexAt(cuts, 9_999)).toBe(1)
    expect(sceneIndexAt(cuts, 10_000)).toBe(2)
    expect(sceneIndexAt(cuts, 25_000)).toBe(3)
    expect(sceneIndexAt(cuts, 99_000)).toBe(4)
  })
})

describe("cutsAreDense", () => {
  it("T-ui-track-21 [Boundary] adjacent cuts closer than 6px are dense; exactly 6px is not; cuts on the ends and empty/zero inputs are ignored", () => {
    // Arrange: 100초 · 1000px → 1px = 100ms
    const at = (...ms: number[]) => cutsAreDense(ms.map(auto), 100_000, 1000)
    // Act / Assert
    expect(at(10_000, 10_500)).toBe(true)
    expect(at(10_000, 10_600)).toBe(false)
    expect(at(10_000, 50_000, 90_000)).toBe(false)
    expect(at(0, 100_000)).toBe(false)
    expect(at()).toBe(false)
    expect(cutsAreDense([auto(10_000), auto(10_100)], 0, 1000)).toBe(false)
    expect(cutsAreDense([auto(10_000), auto(10_100)], 100_000, 0)).toBe(false)
  })

  it("T-ui-track-21b [Boundary] thousands of cuts are detected as dense without scanning past the first close pair", () => {
    // Arrange
    const many = Array.from({ length: 5000 }, (_, i) => auto(i * 20))
    // Act / Assert
    expect(cutsAreDense(many.slice(1), 100_000, 1000)).toBe(true)
  })
})

describe("railBreakMask", () => {
  it("T-ui-track-22 [Happy] one transparent 2px gap per inner cut as percentage stops; null when there is nothing to break", () => {
    // Arrange / Act
    const mask = railBreakMask([auto(10_000), auto(60_000)], 100_000)
    // Assert
    expect(mask).toBe(
      "linear-gradient(to right, #000 0px calc(10.0000% - 1px), transparent calc(10.0000% - 1px) calc(10.0000% + 1px), #000 calc(10.0000% + 1px) calc(60.0000% - 1px), transparent calc(60.0000% - 1px) calc(60.0000% + 1px), #000 calc(60.0000% + 1px) 100%)"
    )
    expect(railBreakMask([], 100_000)).toBeNull()
    expect(railBreakMask([auto(0), auto(100_000), auto(120_000)], 100_000)).toBeNull()
    expect(railBreakMask([auto(10_000)], 0)).toBeNull()
  })
})
