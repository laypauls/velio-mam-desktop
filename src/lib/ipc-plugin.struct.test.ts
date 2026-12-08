// Categories: Happy (T-ui-ipc-struct-07~09 fixture)  / Happy (T-ui-ipc-struct-01, 04, T-ui-ipc-pbundled-01, 02) / Boundary (02 reset arg, 06 limits) / Validation (03 filter serialization, 05 error code) / External (pbundled-03 rejection)
import { invoke } from "@tauri-apps/api/core"
import { listen } from "@tauri-apps/api/event"
import { beforeEach, describe, expect, it, vi } from "vitest"
import ko from "@/i18n/locales/ko.json"
import { copyErrorKey } from "@/components/settings/PluginCopySourceDialog"
import { errorKey, isCommandError } from "@/lib/errors"
import type { CommandError, SearchIndex, SearchIndexSection, SearchRequest } from "@/lib/ipc-contract"
import {
  PLUGIN_PERMISSIONS,
  STRUCT_ASSET_INFO_MAX,
  STRUCT_CHANGED_EVENT,
  STRUCT_MAX_ASSETS,
  onStructChanged,
  pluginCopyBundledSource,
  pluginListBundled,
  pluginReinstallBundled,
  pluginSetEnabled,
  searchAssets,
  structAcceptSuggestion,
  structAssetInfo,
  structChildren,
  structFindNodes,
  structGroupSeries,
  structGroupSeriesIndex,
  structMergeNode,
  structMoveAsset,
  structNodeMerges,
  structNodePath,
  structTrees,
  structUnmergeNode,
  type BundledPluginInfo,
  type PluginErrorCode,
  type PluginProviderInfo,
  type StructAssetInfo,
  type StructChanged,
  type StructChildrenPage,
  type StructExcludedBy,
  type StructMergeInfo,
  type StructNodeInfo,
  type StructNodeMatch,
  type StructNodePath,
  type StructSeriesItem,
  type StructSeriesPage,
  type StructTreeInfo,
} from "./ipc"
import { DEFAULT_FILTERS, effectiveFilters } from "@/stores/search"
import fixtureJson from "../../src-tauri/src/plugin_ipc_fixture.json"

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }))
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }))

/** 공유 픽스처 — Rust 쪽 테스트(T-ipc-struct-*)가 같은 파일을 검증한다 */
const fx = fixtureJson as unknown as {
  structTreeInfo: StructTreeInfo
  structNodeInfo: StructNodeInfo
  structChildrenPage: StructChildrenPage
  structChildrenPageLast: StructChildrenPage
  structNodePath: StructNodePath
  structSeriesItem: StructSeriesItem
  structSeriesItemPlain: StructSeriesItem
  structSeriesPage: StructSeriesPage
  structSeriesPageLast: StructSeriesPage
  structSeriesIndex: SearchIndex
  structNodeMatch: StructNodeMatch
  structAssetInfo: StructAssetInfo
  structAssetInfoPlain: StructAssetInfo
  structMergeInfo: StructMergeInfo
  structUpdated: { updated: number }
  structChanged: StructChanged
  structEventName: string
  bundledPluginInfo: BundledPluginInfo
  bundledPluginInfoRemoved: BundledPluginInfo
  bundledCopyResult: { path: string }
}

/** 컴파일 타임 완전성: 계약에 필드가 생기면 이 리터럴이 깨진다 */
const KEYS = {
  tree: { pluginId: 1, providerId: 1, title: 1, pluginName: 1, maxDepth: 1, classified: 1, unclassified: 1, review: 1, unprocessed: 1, rootCount: 1, excludedBy: 1, enrichments: 1 } satisfies Record<keyof StructTreeInfo, 1>,
  excludedBy: { providerId: 1, title: 1 } satisfies Record<keyof StructExcludedBy, 1>,
  node: { nodeId: 1, title: 1, depth: 1, count: 1, hasChildren: 1, merged: 1 } satisfies Record<keyof StructNodeInfo, 1>,
  match: { nodeId: 1, title: 1, depth: 1, count: 1, hasChildren: 1, merged: 1, path: 1 } satisfies Record<keyof StructNodeMatch, 1>,
  page: { items: 1, nextCursor: 1 } satisfies Record<keyof StructChildrenPage, 1>,
  path: { path: 1, count: 1 } satisfies Record<keyof StructNodePath, 1>,
  asset: { assetId: 1, label: 1, overridden: 1, suggestion: 1 } satisfies Record<keyof StructAssetInfo, 1>,
  series: { pluginId: 1, providerId: 1, nodeId: 1, title: 1, count: 1, coverAssetId: 1, enrichments: 1 } satisfies Record<keyof StructSeriesItem, 1>,
  seriesPage: { items: 1, nextCursor: 1, total: 1 } satisfies Record<keyof StructSeriesPage, 1>,
  index: { total: 1, generation: 1, kind: 1, sections: 1 } satisfies Record<keyof SearchIndex, 1>,
  indexSection: { key: 1, label: 1, count: 1 } satisfies Record<keyof SearchIndexSection, 1>,
  merge: { nodeId: 1, title: 1 } satisfies Record<keyof StructMergeInfo, 1>,
  changed: { pluginId: 1, providerId: 1 } satisfies Record<keyof StructChanged, 1>,
  bundled: { id: 1, version: 1, displayName: 1, installed: 1, removed: 1 } satisfies Record<keyof BundledPluginInfo, 1>,
}
const keysOf = (o: object) => Object.keys(o).sort()
const expected = (k: object) => Object.keys(k).sort()

const P = "app.velio.series-mapper"
const V = "tv"

beforeEach(() => {
  vi.mocked(invoke).mockReset()
  vi.mocked(listen).mockReset()
})

describe("struct ipc wrappers", () => {
  const cases: { name: string; call: () => Promise<unknown>; command: string; args?: Record<string, unknown> }[] = [
    { name: "structTrees", call: () => structTrees(), command: "struct_trees" },
    { name: "structChildren", call: () => structChildren(P, V, null, null, 100), command: "struct_children", args: { pluginId: P, providerId: V, nodeId: null, cursor: null, limit: 100 } },
    { name: "structChildren(node)", call: () => structChildren(P, V, 7, "100", 50), command: "struct_children", args: { pluginId: P, providerId: V, nodeId: 7, cursor: "100", limit: 50 } },
    { name: "structNodePath", call: () => structNodePath(P, V, 7), command: "struct_node_path", args: { pluginId: P, providerId: V, nodeId: 7 } },
    { name: "structFindNodes", call: () => structFindNodes(P, V, "브레이킹", 20), command: "struct_find_nodes", args: { pluginId: P, providerId: V, query: "브레이킹", limit: 20 } },
    { name: "structAssetInfo", call: () => structAssetInfo(P, V, [1, 2]), command: "struct_asset_info", args: { pluginId: P, providerId: V, assetIds: [1, 2] } },
    { name: "structMoveAsset", call: () => structMoveAsset(P, V, [1, 2], 7), command: "struct_move_asset", args: { pluginId: P, providerId: V, assetIds: [1, 2], nodeId: 7 } },
    { name: "structMoveAsset(exclude)", call: () => structMoveAsset(P, V, [3], null), command: "struct_move_asset", args: { pluginId: P, providerId: V, assetIds: [3], nodeId: null } },
    { name: "structAcceptSuggestion", call: () => structAcceptSuggestion(P, V, [4]), command: "struct_accept_suggestion", args: { pluginId: P, providerId: V, assetIds: [4] } },
    { name: "structMergeNode", call: () => structMergeNode(P, V, 6, 5), command: "struct_merge_node", args: { pluginId: P, providerId: V, fromNodeId: 6, toNodeId: 5 } },
    { name: "structUnmergeNode", call: () => structUnmergeNode(P, V, 6), command: "struct_unmerge_node", args: { pluginId: P, providerId: V, fromNodeId: 6 } },
    { name: "structNodeMerges", call: () => structNodeMerges(P, V, 5), command: "struct_node_merges", args: { pluginId: P, providerId: V, nodeId: 5 } },
    { name: "structGroupSeries", call: () => structGroupSeries(3, null, 60), command: "struct_group_series", args: { groupId: 3, cursor: null, limit: 60 } },
    { name: "structGroupSeries(cursor)", call: () => structGroupSeries(3, "sr1:60", 200), command: "struct_group_series", args: { groupId: 3, cursor: "sr1:60", limit: 200 } },
    { name: "structGroupSeriesIndex", call: () => structGroupSeriesIndex(3), command: "struct_group_series_index", args: { groupId: 3 } },
  ]

  it("T-ui-ipc-struct-01 [Happy] each wrapper invokes the exact command with the exact camelCase args and returns the server value", async () => {
    for (const c of cases) {
      // Arrange
      vi.mocked(invoke).mockReset()
      const value = { marker: c.name }
      vi.mocked(invoke).mockResolvedValue(value)
      // Act
      const got = await c.call()
      // Assert
      expect(vi.mocked(invoke).mock.calls, c.name).toEqual([c.args ? [c.command, c.args] : [c.command]])
      expect(got, c.name).toBe(value)
    }
  })

  it("T-ui-ipc-struct-01b [External] a rejected invoke propagates the CommandError unchanged for every wrapper", async () => {
    const err: CommandError = { code: "not_found", message: "node" }
    for (const c of cases) {
      vi.mocked(invoke).mockReset()
      vi.mocked(invoke).mockRejectedValueOnce(err)
      await expect(c.call(), c.name).rejects.toBe(err)
    }
  })

  it("T-ui-ipc-struct-02 [Boundary] reset=true sends reset and ignores nodeId; omitted/false never sends the key (the server treats it as absent)", async () => {
    // Arrange
    vi.mocked(invoke).mockResolvedValue({ updated: 2 })
    // Act
    await structMoveAsset(P, V, [1, 2], 9, true)
    await structMoveAsset(P, V, [1, 2], 9, false)
    // Assert: reset 은 nodeId 가 있어도 그대로 보낸다(서버가 무시) — 래퍼는 값을 가공하지 않는다
    expect(vi.mocked(invoke).mock.calls[0]).toEqual(["struct_move_asset", { pluginId: P, providerId: V, assetIds: [1, 2], nodeId: 9, reset: true }])
    expect(vi.mocked(invoke).mock.calls[1]).toEqual(["struct_move_asset", { pluginId: P, providerId: V, assetIds: [1, 2], nodeId: 9 }])
  })

  it("T-ui-ipc-struct-03 [Validation] structNode filter serializes inside search_assets; a structure view carries only kind/offline/missing user filters", async () => {
    // Arrange: 사용자가 다른 필터도 켜 둔 상태에서 구성 노드(숫자·가상) 보기
    const user = { ...DEFAULT_FILTERS, mediaTypes: ["video" as const], includeOffline: false, favoritesOnly: true, ratingMin: 3, tagIds: [4], sizeMin: 10 }
    vi.mocked(invoke).mockResolvedValue({})
    // Act
    const numeric = effectiveFilters({ kind: "structNode", pluginId: P, providerId: V, node: 7 }, user)
    const review = effectiveFilters({ kind: "structNode", pluginId: P, providerId: V, node: "review" }, user)
    const req: SearchRequest = { query: "", filters: numeric, sort: { field: "structOrder", direction: "asc" }, limit: 100, cursor: null }
    await searchAssets(req)
    // Assert
    expect(numeric).toEqual({ ...DEFAULT_FILTERS, mediaTypes: ["video"], includeOffline: false, structNode: { pluginId: P, providerId: V, node: 7 } })
    expect(review.structNode).toEqual({ pluginId: P, providerId: V, node: "review" })
    expect(JSON.parse(JSON.stringify(vi.mocked(invoke).mock.calls[0][1]))).toEqual({ req })
    expect(vi.mocked(invoke).mock.calls[0][0]).toBe("search_assets")
    // 다른 보기에서는 키가 실리지 않는다
    expect(effectiveFilters({ kind: "all" }, user)).not.toHaveProperty("structNode")
  })

  it("T-ui-ipc-struct-04 [Happy] onStructChanged subscribes to plugin://struct-changed, forwards the payload and returns unlisten", async () => {
    // Arrange
    const unlisten = vi.fn()
    let registered: ((e: { payload: StructChanged }) => void) | undefined
    vi.mocked(listen).mockImplementation(async (_name, cb) => {
      registered = cb as typeof registered
      return unlisten
    })
    const handler = vi.fn()
    // Act
    const off = await onStructChanged(handler)
    registered?.({ payload: { pluginId: P, providerId: V } })
    // Assert
    expect(STRUCT_CHANGED_EVENT).toBe("plugin://struct-changed")
    expect(vi.mocked(listen).mock.calls[0][0]).toBe("plugin://struct-changed")
    expect(handler.mock.calls).toEqual([[{ pluginId: P, providerId: V }]])
    expect(off).toBe(unlisten)
  })

  it("T-ui-ipc-struct-05 [Validation] plugin_consent_required is a known CommandError code with its own errors.* text; pluginSetEnabled passes it through", async () => {
    // Arrange
    const code: PluginErrorCode = "plugin_consent_required"
    const err: CommandError = { code, message: "consent" }
    vi.mocked(invoke).mockRejectedValueOnce(err)
    // Act + Assert
    expect(isCommandError(err)).toBe(true)
    expect(errorKey(err)).toBe("errors.plugin_consent_required")
    expect((ko.errors as Record<string, string>)[code]).toBeTruthy()
    await expect(pluginSetEnabled(P, true)).rejects.toBe(err)
    // AI 외부 전송용 consent_required 와 구분된다
    expect(errorKey({ code: "consent_required", message: "x" })).toBe("errors.consent_required")
  })

  it("T-ui-ipc-struct-06 [Boundary] contract constants: asset.read.location permission, structure provider kind, batch limits", () => {
    // Arrange: 컴파일 타임 — structure provider 는 structure 필드를 가진다
    const provider: PluginProviderInfo = {
      id: V, title: "TV", kind: "structure", assetKinds: ["video"], fileExtension: null,
      structure: { maxDepth: 2, minMembers: 1, minConfidence: 0.6, usesSiblings: true, shape: "series" }, enrichment: null,
    }
    const other: PluginProviderInfo = { id: "m", title: "M", kind: "metadata", assetKinds: ["image"], fileExtension: null, structure: null, enrichment: null }
    // Assert
    expect(PLUGIN_PERMISSIONS).toContain("asset.read.location")
    expect(provider.structure?.maxDepth).toBe(2)
    expect(other.structure).toBeNull()
    expect(STRUCT_MAX_ASSETS).toBe(5000)
    expect(STRUCT_ASSET_INFO_MAX).toBe(200)
  })
})

describe("struct fixture contract", () => {
  it("T-ui-ipc-struct-07 [Boundary] every struct fixture sample has exactly the key set of its TS type (no extra, no missing)", () => {
    // Arrange + Act + Assert
    expect(keysOf(fx.structTreeInfo)).toEqual(expected(KEYS.tree))
    const trees = Object.entries(fixtureJson).filter(([k]) => k.startsWith("structTreeInfo"))
    expect(trees.length).toBeGreaterThan(0)
    for (const [, v] of trees) expect(keysOf(v as StructTreeInfo)).toEqual(expected(KEYS.tree))
    expect(keysOf(fx.structNodeInfo)).toEqual(expected(KEYS.node))
    expect(keysOf(fx.structNodeMatch)).toEqual(expected(KEYS.match))
    expect(keysOf(fx.structChildrenPage)).toEqual(expected(KEYS.page))
    expect(keysOf(fx.structChildrenPageLast)).toEqual(expected(KEYS.page))
    expect(keysOf(fx.structNodePath)).toEqual(expected(KEYS.path))
    expect(keysOf(fx.structAssetInfo)).toEqual(expected(KEYS.asset))
    expect(keysOf(fx.structAssetInfoPlain)).toEqual(expected(KEYS.asset))
    expect(keysOf(fx.structMergeInfo)).toEqual(expected(KEYS.merge))
    expect(keysOf(fx.structChanged)).toEqual(expected(KEYS.changed))
    expect(keysOf(fx.structUpdated)).toEqual(["updated"])
    expect(keysOf(fx.bundledPluginInfo)).toEqual(expected(KEYS.bundled))
    expect(keysOf(fx.bundledPluginInfoRemoved)).toEqual(expected(KEYS.bundled))
    expect(keysOf(fx.bundledCopyResult)).toEqual(["path"])
    for (const n of fx.structChildrenPage.items) expect(keysOf(n)).toEqual(expected(KEYS.node))
    // 그룹 시리즈 그리드 (T-ui-ipc-struct-11) — Rust `T-ipc-struct-04b` 가 같은 픽스처를 직렬화로 검증한다
    expect(keysOf(fx.structSeriesItem)).toEqual(expected(KEYS.series))
    expect(keysOf(fx.structSeriesItemPlain)).toEqual(expected(KEYS.series))
    expect(keysOf(fx.structSeriesPage)).toEqual(expected(KEYS.seriesPage))
    expect(keysOf(fx.structSeriesPageLast)).toEqual(expected(KEYS.seriesPage))
    for (const it of fx.structSeriesPage.items) expect(keysOf(it)).toEqual(expected(KEYS.series))
    expect(keysOf(fx.structSeriesIndex)).toEqual(expected(KEYS.index))
    for (const sec of fx.structSeriesIndex.sections) expect(keysOf(sec)).toEqual(expected(KEYS.indexSection))
    for (const m of [fx.structNodePath.path, fx.structNodeMatch.path, fx.structAssetInfo.suggestion ?? []].flat()) expect(keysOf(m)).toEqual(expected(KEYS.merge))
  })

  it("T-ui-ipc-struct-10 [Boundary] StructTreeInfo carries excludedBy (shared fixture); effectiveFilters carries a virtual node (unclassified)", async () => {
    // Arrange
    const user = { ...DEFAULT_FILTERS, mediaTypes: ["video" as const], favoritesOnly: true, tagIds: [4] }
    vi.mocked(invoke).mockResolvedValue({})
    // Act
    const filters = effectiveFilters({ kind: "structNode", pluginId: P, providerId: "movies", node: "unclassified" }, user)
    const req: SearchRequest = { query: "", filters, sort: { field: "structOrder", direction: "asc" }, limit: 100, cursor: null }
    await searchAssets(req)
    // Assert: 중첩 키
    const withExcluded = Object.values(fixtureJson).find((v) => typeof v === "object" && v !== null && "excludedBy" in v && Array.isArray(v.excludedBy) && v.excludedBy.length > 0) as StructTreeInfo | undefined
    expect(withExcluded).toBeDefined()
    expect(keysOf(withExcluded!.excludedBy[0])).toEqual(expected(KEYS.excludedBy))
    expect(filters.structNode).toEqual({ pluginId: P, providerId: "movies", node: "unclassified" })
    expect(JSON.parse(JSON.stringify(vi.mocked(invoke).mock.calls[0][1]))).toEqual({ req })
  })

  it("T-ui-ipc-struct-08 [Happy] fixture samples carry the semantics the UI relies on: last page ends the cursor, plain asset has no suggestion, opaque cursor, event name", () => {
    // Assert
    expect(fx.structChildrenPage.nextCursor).toEqual(expect.any(String))
    expect(fx.structChildrenPageLast).toEqual({ items: [], nextCursor: null })
    expect(fx.structAssetInfo.suggestion?.length).toBeGreaterThan(0)
    expect(fx.structAssetInfoPlain).toMatchObject({ label: null, suggestion: null, overridden: true })
    expect(fx.structNodeInfo.depth).toBeGreaterThanOrEqual(1)
    expect(fx.structChildrenPage.items.some((n) => n.merged)).toBe(true)
    expect(fx.structEventName).toBe(STRUCT_CHANGED_EVENT)
    // 배너 조건은 installed === false && removed — 설치 중인 항목은 removed 여도 배너 대상이 아니다
    expect(fx.bundledPluginInfo).toMatchObject({ installed: true, removed: false })
    expect(fx.bundledPluginInfoRemoved).toMatchObject({ installed: false, removed: true })
  })

  it("T-ui-ipc-struct-11 [Happy] series fixture semantics: cover may be null, tmdb only as the literal, the index is an initial index with positive counts summing under total", () => {
    // Assert
    expect(fx.structSeriesItem.coverAssetId).toEqual(expect.any(Number))
    expect(fx.structSeriesItem.enrichments).toEqual([{ pluginId: "app.velio.tmdb", source: "tmdb" }])
    expect(fx.structSeriesItemPlain).toMatchObject({ coverAssetId: null, enrichments: [] })
    expect(fx.structSeriesPage.nextCursor).toMatch(/^sr1:\d+$/)
    expect(fx.structSeriesPageLast).toEqual({ items: [], nextCursor: null, total: 0 })
    expect(fx.structSeriesIndex.kind).toBe("initial")
    expect(fx.structSeriesIndex.sections.every((s) => s.label === null && s.count >= 1)).toBe(true)
    expect(fx.structSeriesIndex.sections.reduce((n, s) => n + s.count, 0)).toBe(fx.structSeriesIndex.total)
  })

  it("T-ui-ipc-struct-09 [Happy] wrappers return the fixture payloads unchanged and the event forwards the fixture payload", async () => {
    // Arrange
    const returns: [() => Promise<unknown>, unknown][] = [
      [() => structTrees(), [fx.structTreeInfo]],
      [() => structChildren(P, V, 11, null, 100), fx.structChildrenPage],
      [() => structNodePath(P, V, 12), fx.structNodePath],
      [() => structFindNodes(P, V, "", 50), [fx.structNodeMatch]],
      [() => structAssetInfo(P, V, [501, 502]), [fx.structAssetInfo, fx.structAssetInfoPlain]],
      [() => structMoveAsset(P, V, [501], 12), fx.structUpdated],
      [() => structAcceptSuggestion(P, V, [501]), fx.structUpdated],
      [() => structMergeNode(P, V, 13, 12), fx.structNodePath],
      [() => structNodeMerges(P, V, 12), [fx.structMergeInfo]],
      [() => structGroupSeries(3, null, 60), fx.structSeriesPage],
      [() => structGroupSeriesIndex(3), fx.structSeriesIndex],
      [() => pluginListBundled(), [fx.bundledPluginInfo, fx.bundledPluginInfoRemoved]],
      [() => pluginCopyBundledSource(P, "D:/Work"), fx.bundledCopyResult],
    ]
    for (const [call, value] of returns) {
      vi.mocked(invoke).mockReset()
      vi.mocked(invoke).mockResolvedValueOnce(value)
      // Act + Assert
      expect(await call()).toBe(value)
    }
    // unmerge 는 null 을 돌려준다
    vi.mocked(invoke).mockResolvedValueOnce(null)
    expect(await structUnmergeNode(P, V, 13)).toBeNull()
    let registered: ((e: { payload: StructChanged }) => void) | undefined
    vi.mocked(listen).mockImplementation(async (_n, cb) => {
      registered = cb as typeof registered
      return () => {}
    })
    const handler = vi.fn()
    await onStructChanged(handler)
    registered?.({ payload: fx.structChanged })
    expect(handler.mock.calls).toEqual([[fx.structChanged]])
  })
})

describe("bundled plugin ipc wrappers", () => {
  it("T-ui-ipc-pbundled-01 [Happy] pluginListBundled invokes plugin_list_bundled and returns the list", async () => {
    // Arrange
    const list = [fx.bundledPluginInfoRemoved]
    vi.mocked(invoke).mockResolvedValue(list)
    // Act
    const got = await pluginListBundled()
    // Assert
    expect(vi.mocked(invoke).mock.calls).toEqual([["plugin_list_bundled"]])
    expect(got).toBe(list)
  })

  it("T-ui-ipc-pbundled-02 [Happy] pluginReinstallBundled sends pluginId camelCase", async () => {
    // Arrange
    vi.mocked(invoke).mockResolvedValue({ id: P })
    // Act
    await pluginReinstallBundled(P)
    // Assert
    expect(vi.mocked(invoke).mock.calls).toEqual([["plugin_reinstall_bundled", { pluginId: P }]])
  })

  it("T-ui-ipc-pbundled-03 [External] pluginCopyBundledSource sends pluginId+destDir; the four invalid_input messages map to dedicated texts, others to errors.*", async () => {
    // Arrange
    vi.mocked(invoke).mockResolvedValueOnce({ path: "D:\\work\\series-mapper" })
    // Act
    const got = await pluginCopyBundledSource(P, "D:\\work")
    // Assert
    expect(vi.mocked(invoke).mock.calls).toEqual([["plugin_copy_bundled_source", { pluginId: P, destDir: "D:\\work" }]])
    expect(got).toEqual({ path: "D:\\work\\series-mapper" })
    const keyOf = (message: string) => copyErrorKey({ code: "invalid_input", message })
    expect(keyOf("destination overlaps a managed folder")).toBe("settings.plugins.copy.error.overlapManaged")
    expect(keyOf("destination overlaps the app data folder")).toBe("settings.plugins.copy.error.overlapAppData")
    expect(keyOf("destination already exists")).toBe("settings.plugins.copy.error.exists")
    expect(keyOf("destDir must be an existing absolute folder")).toBe("settings.plugins.copy.error.notFolder")
    expect(keyOf("something else")).toBe("errors.invalid_input")
    expect(copyErrorKey({ code: "io", message: "destination already exists" })).toBe("errors.io")
    expect(copyErrorKey(new Error("x"))).toBe("errors.internal")
  })
})
