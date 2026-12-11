// Categories: Happy (T-ui-structview-01) / Business rule (02 memory across pinned views, 03 request sort) / Boundary (04 filters)
import { beforeEach, describe, expect, it } from "vitest"
import { DEFAULT_FILTERS, DEFAULT_SORT, STRUCT_SORT, effectiveFilters, isStructView, requestSort, resetAllStores, useSearchStore } from "@/stores"

const search = () => useSearchStore.getState()
const NODE = { kind: "structNode", pluginId: "p", providerId: "tv", node: 7 } as const

beforeEach(() => resetAllStores())

describe("structure view store", () => {
  it("T-ui-structview-01 [Happy] entering a structure view sets structOrder asc and remembers the previous sort; leaving restores it", () => {
    // Arrange
    search().setSort({ field: "name", direction: "desc" })
    // Act
    search().setView(NODE)
    // Assert
    expect(search().sort).toEqual(STRUCT_SORT)
    expect(search().sortBeforeCollection).toEqual({ field: "name", direction: "desc" })
    search().setView({ kind: "all" })
    expect(search().sort).toEqual({ field: "name", direction: "desc" })
    expect(search().sortBeforeCollection).toBeNull()
  })

  it("T-ui-structview-02 [Business rule] moving between structure nodes and collections keeps the original sort memory", () => {
    // Arrange
    search().setSort({ field: "size", direction: "asc" })
    // Act: 노드 → 가상 노드 → 컬렉션 → 노드 → 전체
    search().setView(NODE)
    search().setView({ ...NODE, node: "review" })
    expect(search().sortBeforeCollection).toEqual({ field: "size", direction: "asc" })
    search().setView({ kind: "collection", collectionId: 2 })
    expect(search().sort.field).toBe("collectionOrder")
    search().setView(NODE)
    expect(search().sort).toEqual(STRUCT_SORT)
    search().setView({ kind: "all" })
    // Assert
    expect(search().sort).toEqual({ field: "size", direction: "asc" })
  })

  it("T-ui-structview-03 [Business rule] the request sort is fixed in a structure view; a stale structOrder outside one falls back to the default", () => {
    // Arrange + Act + Assert
    expect(requestSort(NODE, DEFAULT_FILTERS, { field: "name", direction: "desc" })).toEqual(STRUCT_SORT)
    expect(requestSort({ kind: "all" }, DEFAULT_FILTERS, STRUCT_SORT)).toEqual(DEFAULT_SORT)
    expect(requestSort({ kind: "all" }, DEFAULT_FILTERS, { field: "name", direction: "desc" })).toEqual({ field: "name", direction: "desc" })
  })

  it("T-ui-structview-04 [Boundary] only media kind / offline / missing carry into the structure filter; isStructView is true only for structNode", () => {
    // Arrange
    const user = { ...DEFAULT_FILTERS, mediaTypes: ["video" as const], includeOffline: false, includeMissing: true, favoritesOnly: true, tagIds: [1], personIds: [3] }
    // Act
    const f = effectiveFilters(NODE, user)
    // Assert
    expect(f).toEqual({ ...DEFAULT_FILTERS, mediaTypes: ["video"], includeOffline: false, includeMissing: true, structNode: { pluginId: "p", providerId: "tv", node: 7 } })
    expect(isStructView(NODE)).toBe(true)
    expect(isStructView({ kind: "collection", collectionId: 1 })).toBe(false)
  })
})
