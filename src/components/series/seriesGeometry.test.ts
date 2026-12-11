// Categories: Happy (T-ui-series-16) / Boundary (T-ui-series-17 empty·narrow·clamp) / Business rule (T-ui-series-18 virtual card sums)
import { describe, expect, it } from "vitest"
import type { StructTreeInfo } from "@/lib/ipc-contract-plugin"
import { virtualEntries } from "./SeriesGallery"
import { SERIES_PAD, firstRow, lastRow, offsetToRevealRow, rowTop, seriesGeometry, visibleRows } from "./seriesGeometry"

describe("series grid geometry", () => {
  it("T-ui-series-16 [Happy] columns fill the width, cards keep 2:3 posters and rows tile evenly", () => {
    // Arrange + Act
    const g = seriesGeometry(1000, 600, 250)
    // Assert
    expect(g.cols).toBe(6)
    expect(g.cell * g.cols + 14 * (g.cols - 1)).toBeLessThanOrEqual(1000 - SERIES_PAD * 2)
    expect(g.posterH).toBe(Math.round(g.cell * 1.5))
    expect(g.rows).toBe(Math.ceil(250 / 6))
    expect(rowTop(g, 3) - rowTop(g, 2)).toBe(g.rowH)
    expect(g.contentH).toBe(SERIES_PAD * 2 + g.rows * g.rowH - 14)
  })

  it("T-ui-series-17 [Boundary] empty and zero-width grids have no rows, the first/last visible rows clamp, and reveal moves the minimum", () => {
    // Arrange
    const g = seriesGeometry(1000, 600, 250)
    // Assert: 빈 목록·폭 0
    expect(visibleRows(seriesGeometry(1000, 600, 0), 0)).toBeNull()
    expect(seriesGeometry(0, 600, 10).cell).toBe(0)
    expect(seriesGeometry(0, 600, 10).cols).toBe(1)
    // 맨 위·맨 아래 클램프
    expect(firstRow(g, 0)).toBe(0)
    expect(lastRow(g, 1e9)).toBe(g.rows - 1)
    expect(visibleRows(g, g.contentH - g.viewportH)?.[1]).toBe(g.rows - 1)
    // 이미 보이는 행은 그대로, 아래 행은 맨 아래에 붙게, 위 행은 위쪽 여백까지
    expect(offsetToRevealRow(g, 0, 0)).toBe(0)
    const below = offsetToRevealRow(g, 10, 0)
    expect(below).toBe(rowTop(g, 10) + g.cardH - g.viewportH + SERIES_PAD)
    expect(offsetToRevealRow(g, 2, below)).toBe(rowTop(g, 2) - SERIES_PAD)
    // 레일이 보내는 위치(행 위쪽)는 그 행이 첫 보이는 행이 된다
    expect(firstRow(g, rowTop(g, 7))).toBe(7)
  })

  it("T-ui-series-18 [Business rule] virtual cards sum each count across structures and point at the first structure that has it", () => {
    // Arrange
    const tree = (providerId: string, over: Partial<StructTreeInfo>) => ({ pluginId: "p", providerId, unclassified: 0, review: 0, ...over }) as StructTreeInfo
    // Act + Assert
    expect(virtualEntries(undefined)).toEqual([])
    expect(virtualEntries([tree("a", {}), tree("b", {})])).toEqual([])
    expect(virtualEntries([tree("a", { review: 2 }), tree("b", { unclassified: 5, review: 3 }), tree("c", { unclassified: 1 })])).toEqual([
      { kind: "unclassified", count: 6, pluginId: "p", providerId: "b" },
      { kind: "review", count: 5, pluginId: "p", providerId: "a" },
    ])
  })
})
