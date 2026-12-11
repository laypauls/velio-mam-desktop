// Categories: Happy (T-ui-mockstruct-01, 03) / Business rule (02 hidden folders, 04 override/reset, 05 merge rules) / Validation (06 gallery constraints)
import { describe, expect, it } from "vitest"
import type { SearchRequest } from "@/lib/ipc-contract"
import type { StructNodeSel } from "@/lib/ipc-contract-plugin"
import { DEFAULT_FILTERS } from "@/stores/search"
import { createMockApi } from "./mock"
import { MOCK_STRUCT_PLUGIN } from "./mock-struct"
import fixtureJson from "../../../src-tauri/src/plugin_ipc_fixture.json"

const fx = fixtureJson as unknown as Record<string, object | object[]>
const keysOf = (o: object) => Object.keys(o).sort()
const fxKeys = (k: string) => keysOf(Array.isArray(fx[k]) ? (fx[k] as object[])[0] : (fx[k] as object))

const P = MOCK_STRUCT_PLUGIN
const api = () => createMockApi({ count: 1500, seed: 3 })
const req = (node: StructNodeSel, over: Partial<SearchRequest> = {}, providerId = "tv"): SearchRequest => ({
  query: "",
  filters: { ...DEFAULT_FILTERS, structNode: { pluginId: P, providerId, node } },
  sort: { field: "structOrder", direction: "asc" },
  limit: 100,
  cursor: null,
  ...over,
})

describe("mock structure api", () => {
  it("T-ui-mockstruct-01 [Happy] two trees (TV 시리즈, 영화 시리즈) with review / unclassified counts; merged-away nodes are not listed and the target says merged", async () => {
    const a = api()
    const trees = await a.structTrees()
    expect(trees.map((t) => t.title)).toEqual(["TV 시리즈", "영화 시리즈"]) // 코드 포인트 순(라틴 → 한글)
    const tv = trees.find((t) => t.providerId === "tv")
    expect(tv && tv.review > 0 && tv.unclassified > 0 && tv.classified > 0 && tv.unprocessed > 0).toBe(true)
    const roots = (await a.structChildren(P, "tv", null, null, 100)).items
    expect(roots.map((n) => n.title)).toContain("오징어 게임")
    expect(roots.map((n) => n.title)).not.toContain("Squid Game") // 오징어 게임에 합쳐져 있다
    expect(roots.find((n) => n.title === "오징어 게임")?.merged).toBe(true)
    expect(roots.find((n) => n.title === "브레이킹 배드")?.hasChildren).toBe(true)
  })

  it("T-ui-mockstruct-02 [Business rule] hidden managed folders drop out of counts and the gallery; unhiding brings them back", async () => {
    const a = api()
    const before = (await a.structTrees()).find((t) => t.providerId === "tv")!
    await a.setFolderHidden(1, true)
    const hidden = (await a.structTrees()).find((t) => t.providerId === "tv")!
    expect(hidden.classified).toBeLessThan(before.classified)
    await a.setFolderHidden(1, false)
    expect((await a.structTrees()).find((t) => t.providerId === "tv")!.classified).toBe(before.classified)
  })

  it("T-ui-mockstruct-03 [Happy] children page by cursor; unknown structure / node is not_found; the node path carries count", async () => {
    const a = api()
    const first = await a.structChildren(P, "tv", null, null, 1)
    expect(first.items).toHaveLength(1)
    expect(first.nextCursor).not.toBeNull()
    const rest = await a.structChildren(P, "tv", null, first.nextCursor, 100)
    expect(rest.items.length).toBeGreaterThan(0)
    await expect(a.structChildren(P, "nope", null, null, 10)).rejects.toMatchObject({ code: "not_found" })
    await expect(a.structNodePath(P, "tv", 999)).rejects.toMatchObject({ code: "not_found" })
    const path = await a.structNodePath(P, "tv", 2)
    expect(path.path.map((p) => p.title)).toEqual(["브레이킹 배드", "시즌 1"])
    expect(path.count).toBeGreaterThan(0)
  })

  it("T-ui-mockstruct-04 [Business rule] moving assets overrides the classification, exclusion lands in 분류되지 않음, reset restores the original, and each edit emits onStructChanged", async () => {
    const a = api()
    const seen: string[] = []
    await a.onStructChanged((c) => seen.push(c.providerId))
    const s1 = await a.searchAssets(req(2))
    const id = s1.items[0].assetId
    // 이동: 시즌 1 → 시즌 2
    await a.structMoveAsset(P, "tv", [id], 3)
    expect((await a.searchAssets(req(2))).items.some((i) => i.assetId === id)).toBe(false)
    expect((await a.searchAssets(req(3))).items.some((i) => i.assetId === id)).toBe(true)
    expect((await a.structAssetInfo(P, "tv", [id]))[0].overridden).toBe(true)
    // 제외
    await a.structMoveAsset(P, "tv", [id], null)
    expect((await a.searchAssets(req("unclassified"))).items.some((i) => i.assetId === id)).toBe(true)
    // 되돌리기
    const reset = await a.structMoveAsset(P, "tv", [id], null, true)
    expect(reset.updated).toBe(1)
    expect((await a.searchAssets(req(2))).items.some((i) => i.assetId === id)).toBe(true)
    expect((await a.structAssetInfo(P, "tv", [id]))[0].overridden).toBe(false)
    expect(seen).toEqual(["tv", "tv", "tv"])
    await expect(a.structMoveAsset(P, "tv", [id], 12345)).rejects.toMatchObject({ code: "not_found" })
  })

  it("T-ui-mockstruct-05 [Business rule] merge: same node / different depth / cycle are rejected, a valid merge moves the assets, unmerge restores, an unknown unmerge is not_found; accept only works on review assets", async () => {
    const a = api()
    await expect(a.structMergeNode(P, "tv", 1, 1)).rejects.toMatchObject({ code: "invalid_input" })
    await expect(a.structMergeNode(P, "tv", 1, 2)).rejects.toMatchObject({ code: "invalid_input" }) // 시즌은 시리즈보다 깊다
    const before = (await a.structChildren(P, "tv", null, null, 100)).items.find((n) => n.title === "나의 아저씨")!
    const merged = await a.structMergeNode(P, "tv", 4, 5)
    expect(merged.path.map((p) => p.title)).toEqual(["오징어 게임"])
    expect((await a.structNodeMerges(P, "tv", 5)).map((m) => m.title).sort()).toEqual(["Squid Game", "나의 아저씨"])
    const roots = (await a.structChildren(P, "tv", null, null, 100)).items
    expect(roots.some((n) => n.title === "나의 아저씨")).toBe(false)
    expect(roots.find((n) => n.title === "오징어 게임")!.count).toBeGreaterThanOrEqual(before.count)
    await a.structUnmergeNode(P, "tv", 4)
    expect((await a.structChildren(P, "tv", null, null, 100)).items.some((n) => n.title === "나의 아저씨")).toBe(true)
    await expect(a.structUnmergeNode(P, "tv", 4)).rejects.toMatchObject({ code: "not_found" })
    // 제안 수락: 확인 필요 자산만
    const review = await a.searchAssets(req("review"))
    const reviewId = review.items[0].assetId
    expect((await a.structAssetInfo(P, "tv", [reviewId]))[0].suggestion?.map((p) => p.title)).toEqual(["브레이킹 배드", "시즌 1"])
    const normal = (await a.searchAssets(req(2))).items[0].assetId
    expect((await a.structAcceptSuggestion(P, "tv", [normal])).updated).toBe(0)
    expect((await a.structAcceptSuggestion(P, "tv", [reviewId])).updated).toBe(1)
    expect((await a.searchAssets(req(3))).items.concat((await a.searchAssets(req(2))).items).some((i) => i.assetId === reviewId)).toBe(true)
  })

  it("T-ui-mockstruct-06 [Validation] the structure gallery rejects a query, a non-structOrder sort and extra filters, and structOrder outside a structure view", async () => {
    const a = api()
    await expect(a.searchAssets(req(2, { query: "x" }))).rejects.toMatchObject({ code: "invalid_input" })
    await expect(a.searchAssets(req(2, { sort: { field: "name", direction: "asc" } }))).rejects.toMatchObject({ code: "invalid_input" })
    await expect(a.searchAssets(req(2, { filters: { ...DEFAULT_FILTERS, favoritesOnly: true, structNode: { pluginId: P, providerId: "tv", node: 2 } } }))).rejects.toMatchObject({ code: "invalid_input" })
    await expect(a.searchAssets({ ...req(2), filters: DEFAULT_FILTERS })).rejects.toMatchObject({ code: "invalid_input" })
    // 정상: 종류 필터는 허용, desc 는 역순
    const asc = await a.searchAssets(req(2))
    const desc = await a.searchAssets(req(2, { sort: { field: "structOrder", direction: "desc" } }))
    expect(asc.total).toBeLessThanOrEqual(100)
    expect(desc.items.map((i) => i.assetId)).toEqual(asc.items.map((i) => i.assetId).reverse())
    expect(asc.items.every((i) => i.mediaType === "video")).toBe(true)
    const idx = await a.searchIndex({ query: "", filters: req(2).filters, sort: { field: "structOrder", direction: "asc" } })
    expect(idx).toMatchObject({ kind: "none", total: asc.total })
  })

  it("T-ui-mockstruct-07 [Boundary] mock results have exactly the shapes of the shared fixture samples (mock parity with the real contract)", async () => {
    // Arrange
    const a = api()
    const tree = (await a.structTrees())[0]
    const page = await a.structChildren(P, "tv", null, null, 100)
    const withKids = page.items.find((n) => n.hasChildren)!
    const found = await a.structFindNodes(P, "tv", "", 50)
    const path = await a.structNodePath(P, "tv", 2)
    const reviewId = (await a.searchAssets(req("review"))).items[0].assetId
    const infos = await a.structAssetInfo(P, "tv", [reviewId, ...Array.from({ length: 150 }, (_, i) => i + 1)])
    const merged = await a.structMergeNode(P, "tv", 4, 1)
    await a.structMoveAsset(P, "tv", [reviewId], 3)
    const updated = await a.structMoveAsset(P, "tv", [reviewId], null)
    await a.structMoveAsset(P, "tv", [reviewId], null, true)
    const merges = await a.structNodeMerges(P, "tv", 1)
    // Assert
    expect(keysOf(tree)).toEqual(fxKeys("structTreeInfo"))
    expect(keysOf(page)).toEqual(fxKeys("structChildrenPage"))
    expect(keysOf(withKids)).toEqual(fxKeys("structNodeInfo"))
    expect(keysOf(found[0])).toEqual(fxKeys("structNodeMatch"))
    expect(keysOf(path)).toEqual(fxKeys("structNodePath"))
    expect(keysOf(path.path[0])).toEqual(fxKeys("structMergeInfo")) // {nodeId, title}
    expect(keysOf(merged)).toEqual(fxKeys("structNodePath"))
    expect(keysOf(updated)).toEqual(keysOf(fx.structUpdated as object))
    expect(infos.length).toBeGreaterThan(0)
    for (const i of infos) expect(keysOf(i)).toEqual(fxKeys("structAssetInfo"))
    expect(infos.some((i) => i.suggestion !== null)).toBe(true)
    expect(keysOf(merges[0])).toEqual(fxKeys("structMergeInfo"))
    expect(await a.structUnmergeNode(P, "tv", 4)).toBeUndefined() // 실제는 null — 래퍼 계약은 void 로 취급한다
    expect(keysOf(page.items[0])).toEqual(fxKeys("structNodeInfo"))
    expect(fx.structChildrenPageLast).toEqual({ items: [], nextCursor: null })
  })

  it("T-ui-mockstruct-08 [Business rule] mock enforces the real argument limits: children limit 1..500, find limit 1..50 and query <= 100, asset_info <= 200, empty/oversized asset lists", async () => {
    // Arrange
    const a = api()
    // Act + Assert
    await expect(a.structChildren(P, "tv", null, null, 0)).rejects.toMatchObject({ code: "invalid_input" })
    await expect(a.structChildren(P, "tv", null, null, 501)).rejects.toMatchObject({ code: "invalid_input" })
    await expect(a.structFindNodes(P, "tv", "", 51)).rejects.toMatchObject({ code: "invalid_input" })
    await expect(a.structFindNodes(P, "tv", "x".repeat(101), 10)).rejects.toMatchObject({ code: "invalid_input" })
    await expect(a.structAssetInfo(P, "tv", Array.from({ length: 201 }, (_, i) => i + 1))).rejects.toMatchObject({ code: "invalid_input" })
    await expect(a.structMoveAsset(P, "tv", [], null)).rejects.toMatchObject({ code: "invalid_input" })
    await expect(a.structMoveAsset(P, "tv", Array.from({ length: 5001 }, (_, i) => i + 1), null)).rejects.toMatchObject({ code: "invalid_input" })
  })

  it("T-ui-mockstruct-10 [Business rule] single films are visible 1st-level nodes (movies minMembers 1), assets classified by the other tree leave 분류되지 않음, tree counts equal the gallery lengths", async () => {
    // Arrange
    const a = api()
    const movies = (node: StructNodeSel) => a.searchAssets(req(node, { limit: 200 }, "movies"))
    const tvPage = (node: StructNodeSel) => a.searchAssets(req(node, { limit: 200 }, "tv"))
    const info = async (providerId: string) => (await a.structTrees()).find((t) => t.providerId === providerId)!
    // Act
    const m = await info("movies")
    const tv = await info("tv")
    const roots = await a.structChildren(P, "movies", null, null, 100)
    // Assert: 트리 정보 — 단독 영화(편 1개) 노드도 1단 노드로 보인다
    expect(roots.items.map((n) => n.title)).toEqual(expect.arrayContaining(["Zebra", "가을 동화", "Baksoo"]))
    expect(m.excludedBy).toEqual([{ providerId: "tv", title: "TV 시리즈" }])
    expect(tv.excludedBy).toEqual([{ providerId: "movies", title: "영화 시리즈" }])
    // 건수 = 갤러리 길이
    expect((await movies("unclassified")).items).toHaveLength(m.unclassified)
    expect((await tvPage("unclassified")).items).toHaveLength(tv.unclassified)
    // 다른 트리에서 분류된 자산은 분류되지 않음에 없다 (tv unclassified ∩ movies 노드)
    const tvUn = new Set((await tvPage("unclassified")).items.map((i) => i.assetId))
    const moviesClassified = new Set((await Promise.all([10, 11, 12, 13, 14].map((n) => movies(n)))).flatMap((p) => p.items.map((i) => i.assetId)))
    expect(moviesClassified.size).toBeGreaterThan(0)
    expect([...tvUn].some((id) => moviesClassified.has(id))).toBe(false)
  })

  it("T-ui-mockstruct-09 [Business rule] a node whose assets are all in hidden folders is not visible: struct_node_path -> not_found (the backend contract the view guard relies on)", async () => {
    // Arrange
    const a = api()
    expect((await a.structNodePath(P, "tv", 2)).count).toBeGreaterThan(0)
    // Act: 모든 관리 폴더를 숨긴다
    for (const f of await a.listFolders()) await a.setFolderHidden(f.folderId, true)
    // Assert
    await expect(a.structNodePath(P, "tv", 2)).rejects.toMatchObject({ code: "not_found" })
  })

  describe("group series (struct_group_series / struct_group_series_index)", () => {
    // Categories: Happy (11 sort·cursor, 12 index) / Validation (13) / Business rule (14 group scope·rootCount)
    const fold = (t: string) => t.normalize("NFC").toLowerCase()
    async function groupOf(a: ReturnType<typeof api>, folderIds: number[]) {
      return (await a.libraryGroupCreate("모음", folderIds)).groupId
    }

    it("T-ui-mockstruct-11 [Happy] series merge every tree's visible 1st-level nodes sorted by the NFC+lowercase key; the cursor continues without gaps or duplicates", async () => {
      // Arrange
      const a = api()
      const g = await groupOf(a, (await a.listFolders()).map((f) => f.folderId))
      // Act
      const all = await a.structGroupSeries(g, null, 200)
      const walked: string[] = []
      let cursor: string | null = null
      do {
        const p: Awaited<ReturnType<typeof a.structGroupSeries>> = await a.structGroupSeries(g, cursor, 3)
        walked.push(...p.items.map((i) => `${i.providerId}:${i.nodeId}`))
        cursor = p.nextCursor
      } while (cursor !== null)
      // Assert
      expect(all.total).toBe(all.items.length)
      expect(all.items.map((i) => fold(i.title))).toEqual(all.items.map((i) => fold(i.title)).sort())
      expect(new Set(all.items.map((i) => i.providerId))).toEqual(new Set(["tv", "movies"]))
      expect(walked).toEqual(all.items.map((i) => `${i.providerId}:${i.nodeId}`))
      expect(all.items.every((i) => i.enrichments.length === 0 && i.count > 0 && i.coverAssetId !== null)).toBe(true)
      expect(all.items.map((i) => i.title)).not.toContain("Squid Game") // 합쳐져 사라진 노드
      expect(keysOf(all.items[0])).toEqual(fxKeys("structSeriesItem"))
      expect(keysOf(all)).toEqual(fxKeys("structSeriesPage"))
    })

    it("T-ui-mockstruct-12 [Happy] the index uses the name initial keys, has no empty section and sums to total", async () => {
      // Arrange
      const a = api()
      const g = await groupOf(a, (await a.listFolders()).map((f) => f.folderId))
      // Act
      const idx = await a.structGroupSeriesIndex(g)
      const list = await a.structGroupSeries(g, null, 200)
      // Assert
      expect(idx.kind).toBe("initial")
      expect(idx.total).toBe(list.total)
      expect(idx.sections.reduce((n, s) => n + s.count, 0)).toBe(idx.total)
      expect(idx.sections.every((s) => s.count > 0 && s.label === null)).toBe(true)
      expect(new Set(idx.sections.map((s) => s.key)).size).toBe(idx.sections.length)
      expect(keysOf(idx)).toEqual(keysOf({ total: 1, generation: 1, kind: 1, sections: 1 }))
    })

    it("T-ui-mockstruct-13 [Validation] limit 1..=200, cursor format and the group id are validated; an unknown group is not_found", async () => {
      // Arrange
      const a = api()
      const g = await groupOf(a, [1])
      // Act / Assert
      for (const bad of [0, 201, 1.5]) await expect(a.structGroupSeries(g, null, bad)).rejects.toMatchObject({ code: "invalid_input" })
      for (const bad of ["", "sr1:", "sr1:x", "c1:1", "1"]) await expect(a.structGroupSeries(g, bad, 10)).rejects.toMatchObject({ code: "invalid_input" })
      await expect(a.structGroupSeries(0, null, 10)).rejects.toMatchObject({ code: "invalid_input" })
      await expect(a.structGroupSeriesIndex(0)).rejects.toMatchObject({ code: "invalid_input" })
      await expect(a.structGroupSeries(g + 99, null, 10)).rejects.toMatchObject({ code: "not_found" })
      await expect(a.structGroupSeriesIndex(g + 99)).rejects.toMatchObject({ code: "not_found" })
      expect((await a.structGroupSeries(g, "sr1:9999", 10)).items).toEqual([])
      expect((await a.structGroupSeries(g, null, 1)).items).toHaveLength(1)
    })

    it("T-ui-mockstruct-14 [Business rule] rootCount is the scoped 1st-level node count (global vs group) and hidden-only groups are empty", async () => {
      // Arrange
      const a = api()
      const folders = (await a.listFolders()).map((f) => f.folderId)
      const g = await groupOf(a, [folders[0]])
      // Act
      const global = await a.structTrees()
      const scoped = await a.structTrees(g)
      const roots = async (p: string, gid?: number) => (await a.structChildren(P, p, null, null, 500, gid)).items.length
      // Assert: rootCount = structChildren(1단) 길이
      for (const t of global) expect(t.rootCount).toBe(await roots(t.providerId))
      for (const t of scoped) expect(t.rootCount).toBe(await roots(t.providerId, g))
      expect(scoped.reduce((n, t) => n + t.rootCount, 0)).toBe((await a.structGroupSeries(g, null, 200)).total)
      expect(scoped.reduce((n, t) => n + t.rootCount, 0)).toBeLessThanOrEqual(global.reduce((n, t) => n + t.rootCount, 0))
      await a.setFolderHidden(folders[0], true)
      expect((await a.structGroupSeries(g, null, 10)).total).toBe(0)
      expect((await a.structGroupSeriesIndex(g)).sections).toEqual([])
    })
  })
})
