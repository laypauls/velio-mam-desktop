// Categories: Happy (T-ui-moment-09b row model) / Boundary (T-ui-moment-09c neighbors, heat positions)
import { describe, expect, it } from "vitest"
import type { AssetSummary } from "@/lib/ipc-contract"
import type { MomentHit, MomentPage } from "@/lib/ipc-contract-moments"
import { buildSceneRows, COLLAPSED_HITS, heatPositions, hitKey, neighborHit } from "./sceneRows"

const asset = (assetId: number): AssetSummary => ({ assetId, fileName: `${assetId}.mp4`, durationMs: 100_000 }) as AssetSummary
const hit = (assetId: number, startMs: number): MomentHit => ({ assetId, startMs, endMs: startMs + 1000, source: "subtitle", text: "t", highlights: [] })
const page = (...groups: [number, number[]][]): MomentPage => ({
  items: groups.flatMap(([id, starts]) => starts.map((s) => hit(id, s))),
  assets: groups.map(([id]) => asset(id)),
  total: 0, totalFiles: groups.length, totalIsCapped: false, nextCursor: null, tookMs: 1,
})

describe("buildSceneRows", () => {
  it("T-ui-moment-09b [Happy] group → first 3 hits → 'more'; expanded shows every hit; short groups have no 'more'", () => {
    // Arrange
    const p = page([1, [10, 20, 30, 40, 50]], [2, [5]])
    // Act
    const collapsed = buildSceneRows([p], new Set())
    const expanded = buildSceneRows([p], new Set([1]))
    // Assert
    expect(collapsed.map((r) => r.kind)).toEqual(["group", "hit", "hit", "hit", "more", "group", "hit"])
    expect(collapsed[4]).toMatchObject({ kind: "more", hidden: 2, expanded: false })
    expect(expanded.map((r) => r.kind)).toEqual(["group", "hit", "hit", "hit", "hit", "hit", "more", "group", "hit"])
    expect(COLLAPSED_HITS).toBe(3)
  })

  it("T-ui-moment-09c [Boundary] a file repeated on a later page is skipped; neighbors clamp at both ends; heat positions need a duration", () => {
    // Arrange
    const rows = buildSceneRows([page([1, [10, 20]]), page([1, [30]], [2, [40]])], new Set())
    const hits = rows.filter((r) => r.kind === "hit")
    // Assert
    expect(hits.map((r) => (r.kind === "hit" ? r.key : ""))).toEqual([hitKey(1, 10), hitKey(1, 20), hitKey(2, 40)])
    expect(neighborHit(rows, null, 1)).toMatchObject({ key: hitKey(1, 10) })
    expect(neighborHit(rows, hitKey(1, 10), -1)).toMatchObject({ key: hitKey(1, 10) })
    expect(neighborHit(rows, hitKey(2, 40), 1)).toMatchObject({ key: hitKey(2, 40) })
    expect(neighborHit([], null, 1)).toBeNull()
    expect(heatPositions([hit(1, 25_000)], 100_000)).toEqual([25])
    expect(heatPositions([hit(1, 25_000)], null)).toEqual([])
    expect(heatPositions([hit(1, 250_000)], 100_000)).toEqual([100])
  })
})
