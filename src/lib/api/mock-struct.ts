import type { CommandError, SearchFilters, SearchIndex, SearchRequest } from "@/lib/ipc-contract"
import type {
  StructAssetInfo,
  StructChanged,
  StructNodeInfo,
  StructNodeMatch,
  StructNodePath,
  StructNodeSel,
  StructPathEntry,
  StructApi,
  StructSeriesItem,
  StructTreeInfo,
} from "@/lib/ipc-contract-plugin"
import type { MockCtx } from "./mock-ctx"
import type { MockDb, Rec } from "./mock-data"
import { groupFolderSet } from "./mock-groups"
import { initialKey } from "./mock-search"
import { TREES, type MockNode, type MockTree } from "./mock-struct-trees"

/** 구성 보기 mock — TV·영화 두 트리(합친 노드·확인 필요·분류되지 않음 포함). 정의 데이터는 `mock-struct-trees.ts`. */

export const MOCK_STRUCT_PLUGIN = "app.velio.series-mapper"
const PLUGIN_NAME = "시리즈 맵핑"

/** 제목 순 — 코드 포인트 비교라 환경(ICU)과 무관하게 결정적이다 */
const byTitle = (a: { title: string }, b: { title: string }) => (a.title < b.title ? -1 : a.title > b.title ? 1 : 0)

const err = (code: CommandError["code"], message: string): CommandError => ({ code, message })

const SERIES_CURSOR = "sr1:"
const SERIES_MAX_LIMIT = 200
/** 시리즈 목록 정렬 키 — NFC + 소문자, 코드 포인트 순 (백엔드 `struct_group_series` 와 같다) */
const foldTitle = (title: string) => title.normalize("NFC").toLowerCase()
const hashOf = (text: string) => {
  let h = 0
  for (let i = 0; i < text.length; i++) h = (h * 31 + text.charCodeAt(i)) % 2_147_483_647
  return h
}

/** 한 mock DB 의 사용자 수정 상태 — 구성 키(`plugin/provider`)별 */
interface TreeState {
  /** assetId → 노드(null = 구성에서 제외) */
  overrides: Map<number, number | null>
  /** 사용자가 합친 노드 from → to (기본 합침 포함) */
  merges: Map<number, number>
}

interface StructState {
  trees: Map<string, TreeState>
  gen: number
  listeners: Set<(c: StructChanged) => void>
  /** 키 = 구성·db 버전·수정 세대·숨김 폴더·그룹 범위 — 그룹 트리와 전역 트리가 번갈아 조회돼도 서로 밀어내지 않게 몇 건 보관한다 */
  cache: Map<string, { byNode: Map<StructNodeSel, Rec[]>; counts: Map<number, number> }>
}

const states = new WeakMap<MockDb, StructState>()

function stateOf(db: MockDb): StructState {
  let s = states.get(db)
  if (!s) {
    s = { trees: new Map(), gen: 0, listeners: new Set(), cache: new Map() }
    states.set(db, s)
  }
  return s
}

const keyOf = (pluginId: string, providerId: string) => `${pluginId}/${providerId}`

function findTree(pluginId: string, providerId: string): MockTree {
  const tree = pluginId === MOCK_STRUCT_PLUGIN ? TREES.find((t) => t.providerId === providerId) : undefined
  if (!tree) throw err("not_found", "structure not found")
  return tree
}

function treeState(db: MockDb, tree: MockTree): TreeState {
  const st = stateOf(db)
  const k = keyOf(MOCK_STRUCT_PLUGIN, tree.providerId)
  let ts = st.trees.get(k)
  if (!ts) {
    ts = { overrides: new Map(), merges: new Map(tree.merges) }
    st.trees.set(k, ts)
  }
  return ts
}

function resolve(ts: TreeState, id: number): number {
  let cur = id
  for (let i = 0; i < 8 && ts.merges.has(cur); i++) cur = ts.merges.get(cur) as number
  return cur
}

const hiddenFolders = (db: MockDb) => new Set(db.folders.filter((f) => f.hidden === true).map((f) => f.folderId))

/** 한 구성에서의 현재 배치(사용자 수정·합침 반영) — 처리 대상이 아니면 undefined */
function placementOf(db: MockDb, tree: MockTree, r: Rec): StructNodeSel | undefined {
  const ts = treeState(db, tree)
  if (ts.overrides.has(r.id)) {
    const o = ts.overrides.get(r.id) ?? null
    return o === null ? "unclassified" : resolve(ts, o)
  }
  const base = tree.place(r)
  if (base === undefined) return undefined
  return typeof base.node === "number" ? resolve(ts, base.node) : base.node
}

/** 다른 구성이 이 자산을 노드(숫자)로 분류했는가 */
function isClassified(db: MockDb, providerId: string, r: Rec): boolean {
  const other = TREES.find((t) => t.providerId === providerId)
  if (!other) return false
  const sel = placementOf(db, other, r)
  return typeof sel === "number"
}

/** 숨김 폴더를 제외한 자산을 노드별로 배치한다 — 자산 id 순. db 버전·수정 세대가 같으면 재사용 */
function census(db: MockDb, tree: MockTree, scope: Set<number> | null = null) {
  const st = stateOf(db)
  const key = `${tree.providerId}:${db.version}:${st.gen}:${[...hiddenFolders(db)].join(",")}:${scope === null ? "all" : [...scope].sort((a, b) => a - b).join(",")}`
  const hit = st.cache.get(key)
  if (hit) return hit
  const hidden = hiddenFolders(db)
  const byNode = new Map<StructNodeSel, Rec[]>()
  const push = (sel: StructNodeSel, r: Rec) => {
    const list = byNode.get(sel)
    if (list) list.push(r)
    else byNode.set(sel, [r])
  }
  for (const r of db.recs) {
    if (r.status !== "active" || hidden.has(r.folderId) || (scope !== null && !scope.has(r.folderId))) continue
    const sel = placementOf(db, tree, r)
    if (sel === undefined) continue
    // 다른 구성(excludeClassifiedBy)이 노드로 분류한 자산은 "분류되지 않음"에서 뺀다
    if (sel === "unclassified" && tree.excludeClassifiedBy.some((id) => isClassified(db, id, r))) continue
    push(sel, r)
  }
  const counts = new Map<number, number>()
  for (const node of tree.nodes) {
    let total = 0
    for (const m of tree.nodes) {
      let cur: number | null = m.id
      while (cur !== null && cur !== node.id) cur = tree.nodes.find((x) => x.id === cur)?.parent ?? null
      if (cur === node.id) total += byNode.get(m.id)?.length ?? 0
    }
    counts.set(node.id, total)
  }
  if (st.cache.size >= 8) st.cache.clear()
  const entry = { byNode, counts }
  st.cache.set(key, entry)
  return entry
}

/** 사용자가 합쳐서 더는 따로 보이지 않는 노드 */
const isMergedAway = (ts: TreeState, id: number) => ts.merges.has(id)

function infoOf(db: MockDb, tree: MockTree, node: MockNode, scope: Set<number> | null = null): StructNodeInfo {
  const ts = treeState(db, tree)
  const c = census(db, tree, scope)
  return {
    nodeId: node.id,
    title: node.title,
    depth: node.depth,
    count: c.counts.get(node.id) ?? 0,
    hasChildren: tree.nodes.some((x) => x.parent === node.id && (c.counts.get(x.id) ?? 0) > 0),
    merged: [...ts.merges.values()].some((to) => to === node.id),
  }
}

const visibleNodes = (db: MockDb, tree: MockTree, scope: Set<number> | null = null) => {
  const ts = treeState(db, tree)
  const c = census(db, tree, scope)
  return tree.nodes.filter((x) => !isMergedAway(ts, x.id) && (c.counts.get(x.id) ?? 0) > 0)
}

function pathOf(tree: MockTree, node: MockNode): StructPathEntry[] {
  const out: StructPathEntry[] = []
  let cur: MockNode | undefined = node
  while (cur) {
    out.unshift({ nodeId: cur.id, title: cur.title })
    const parent: number | null = cur.parent
    cur = parent === null ? undefined : tree.nodes.find((x) => x.id === parent)
  }
  return out
}

function nodeOrThrow(tree: MockTree, id: number): MockNode {
  const node = tree.nodes.find((x) => x.id === id)
  if (!node) throw err("not_found", "node not found")
  return node
}

const isUnder = (tree: MockTree, id: number, ancestor: number): boolean => {
  let cur: number | null = id
  while (cur !== null) {
    if (cur === ancestor) return true
    cur = tree.nodes.find((x) => x.id === cur)?.parent ?? null
  }
  return false
}

/** `search_assets` 의 구성 노드 분기 — 질의·정렬·다른 필터 제약은 백엔드(§7.3)와 같다. 자산 id 순(정렬 asc) 배열을 돌려준다 */
export function structRecs(db: MockDb, req: Pick<SearchRequest, "query" | "sort" | "filters">): Rec[] {
  const ref = req.filters.structNode
  if (!ref) return []
  if (req.query.trim() !== "" || req.sort.field !== "structOrder") throw err("invalid_input", "structNode")
  const f: SearchFilters = req.filters
  // 허용 필터 외에 값이 있으면 거부한다
  if (f.favoritesOnly || f.ratingMin !== null || f.ratingMax !== null || f.capturedFrom !== null || f.capturedTo !== null || f.sizeMin !== null || f.sizeMax !== null || f.durationMinMs !== null || f.durationMaxMs !== null || f.folder !== null || f.collectionId !== null || f.tagIds.length > 0 || (f.personIds?.length ?? 0) > 0 || (f.userFields?.length ?? 0) > 0) {
    throw err("invalid_input", "structNode")
  }
  const tree = findTree(ref.pluginId, ref.providerId)
  const c = census(db, tree, f.groupId == null ? null : groupFolderSet(db, f.groupId))
  let recs: Rec[]
  if (typeof ref.node === "number") {
    nodeOrThrow(tree, ref.node)
    const ids = tree.nodes.filter((x) => isUnder(tree, x.id, ref.node as number)).map((x) => x.id)
    recs = ids.flatMap((id) => c.byNode.get(id) ?? [])
  } else recs = c.byNode.get(ref.node) ?? []
  const kinds = f.mediaTypes
  const out = recs.filter(
    (r) => (kinds.length === 0 || kinds.includes(r.type)) && !(r.avail === "offline" && !f.includeOffline) && !(r.avail === "missing" && !f.includeMissing),
  )
  out.sort((a, b) => a.id - b.id)
  return req.sort.direction === "desc" ? out.reverse() : out
}

/** 구성 보기 mock — 사용자 수정은 메모리에만 있고, 바뀌면 `onStructChanged` 구독자에게 알린다. */
export function createMockStruct({ db, wait, rec }: MockCtx): StructApi {
  const emit = (tree: MockTree) => {
    const st = stateOf(db())
    st.gen++
    st.cache.clear()
    db().version++
    for (const h of st.listeners) h({ pluginId: MOCK_STRUCT_PLUGIN, providerId: tree.providerId })
  }

  const treeInfo = (tree: MockTree, scope: Set<number> | null = null): StructTreeInfo => {
    const d = db()
    const c = census(d, tree, scope)
    const classified = tree.nodes.reduce((sum, x) => sum + (c.byNode.get(x.id)?.length ?? 0), 0)
    const hidden = hiddenFolders(d)
    const unprocessed = d.recs.filter((r) => r.status === "active" && r.type === "video" && !hidden.has(r.folderId) && (scope === null || scope.has(r.folderId)) && tree.place(r) === undefined && r.id % 9 === 0).length
    return {
      pluginId: MOCK_STRUCT_PLUGIN,
      providerId: tree.providerId,
      title: tree.title,
      pluginName: PLUGIN_NAME,
      maxDepth: tree.maxDepth,
      classified,
      unclassified: c.byNode.get("unclassified")?.length ?? 0,
      review: c.byNode.get("review")?.length ?? 0,
      unprocessed,
      rootCount: visibleNodes(d, tree, scope).filter((x) => x.parent === null).length,
      enrichments: [], // mock 에는 보강 플러그인이 없다 — 보강이 붙은 모양은 `src/test/tmdb.ts` 표본으로 시험한다
      excludedBy: tree.excludeClassifiedBy.flatMap((id) => {
        const other = TREES.find((t) => t.providerId === id)
        return other ? [{ providerId: id, title: other.title }] : []
      }),
    }
  }

  /** 그룹의 합친 시리즈 목록 — 모든 mock 구성의 1단 표시 노드를 제목 키 → 제목 → 구성 → 노드 순으로 */
  const seriesList = (groupId: number): StructSeriesItem[] => {
    const d = db()
    const scope = groupFolderSet(d, groupId) // 없는 그룹 not_found, 잘못된 id invalid_input
    const rows = TREES.flatMap((tree) => {
      const c = census(d, tree, scope)
      return visibleNodes(d, tree, scope)
        .filter((x) => x.parent === null)
        .map((x) => {
          const under = tree.nodes.filter((m) => isUnder(tree, m.id, x.id)).flatMap((m) => c.byNode.get(m.id) ?? [])
          const cover = under.filter((r) => r.avail !== "missing").reduce<number | null>((min, r) => (min === null || r.id < min ? r.id : min), null)
          const item: StructSeriesItem = { pluginId: MOCK_STRUCT_PLUGIN, providerId: tree.providerId, nodeId: x.id, title: x.title, count: c.counts.get(x.id) ?? 0, coverAssetId: cover, enrichments: [] }
          return item
        })
    })
    const cmp = (a: string, b: string) => (a < b ? -1 : a > b ? 1 : 0)
    return rows.sort((a, b) => cmp(foldTitle(a.title), foldTitle(b.title)) || cmp(a.title, b.title) || cmp(a.providerId, b.providerId) || a.nodeId - b.nodeId)
  }

  const apply = async (pluginId: string, providerId: string, assetIds: number[], fn: (tree: MockTree, ts: TreeState, assetId: number) => boolean) => {
    await wait()
    const tree = findTree(pluginId, providerId)
    if (assetIds.length < 1 || assetIds.length > 5000) throw err("invalid_input", "assetIds")
    const ts = treeState(db(), tree)
    let updated = 0
    for (const id of assetIds) if (rec(id).status === "active" && fn(tree, ts, id)) updated++
    emit(tree)
    return { updated }
  }

  return {
    structTrees: async (groupId) => {
      await wait()
      const scope = groupId == null ? null : groupFolderSet(db(), groupId)
      return TREES.map((t) => treeInfo(t, scope)).sort(byTitle)
    },
    structChildren: async (pluginId, providerId, nodeId, cursor, limit, groupId) => {
      await wait()
      if (!Number.isInteger(limit) || limit < 1 || limit > 500) throw err("invalid_input", "limit")
      const tree = findTree(pluginId, providerId)
      const d = db()
      if (nodeId !== null) nodeOrThrow(tree, nodeId)
      const offset = cursor === null ? 0 : Number(cursor)
      if (!Number.isInteger(offset) || offset < 0) throw err("invalid_input", "cursor")
      const scope = groupId == null ? null : groupFolderSet(d, groupId)
      const all = visibleNodes(d, tree, scope)
        .filter((x) => x.parent === nodeId)
        .sort(byTitle)
      const items = all.slice(offset, offset + limit).map((x) => infoOf(d, tree, x, scope))
      return { items, nextCursor: offset + limit < all.length ? String(offset + limit) : null }
    },
    structNodePath: async (pluginId, providerId, nodeId, groupId): Promise<StructNodePath> => {
      await wait()
      const tree = findTree(pluginId, providerId)
      const node = nodeOrThrow(tree, nodeId)
      if (isMergedAway(treeState(db(), tree), nodeId)) throw err("not_found", "node merged")
      const count = census(db(), tree, groupId == null ? null : groupFolderSet(db(), groupId)).counts.get(nodeId) ?? 0
      if (count === 0) throw err("not_found", "node not visible") // 백엔드와 같다 — 숨김 폴더뿐인 노드는 보이지 않는다
      return { path: pathOf(tree, node), count }
    },
    structFindNodes: async (pluginId, providerId, query, limit): Promise<StructNodeMatch[]> => {
      await wait()
      if (query.length > 100 || limit < 1 || limit > 50) throw err("invalid_input", "query")
      const tree = findTree(pluginId, providerId)
      const d = db()
      const q = query.trim().toLowerCase()
      return visibleNodes(d, tree)
        .filter((x) => q === "" || x.title.toLowerCase().includes(q))
        .sort(byTitle)
        .slice(0, limit)
        .map((x) => ({ ...infoOf(d, tree, x), path: pathOf(tree, x) }))
    },
    structAssetInfo: async (pluginId, providerId, assetIds): Promise<StructAssetInfo[]> => {
      await wait()
      if (assetIds.length > 200) throw err("invalid_input", "assetIds")
      const tree = findTree(pluginId, providerId)
      const ts = treeState(db(), tree)
      const out: StructAssetInfo[] = []
      for (const id of assetIds) {
        const r = rec(id)
        const base = tree.place(r)
        const overridden = ts.overrides.has(id)
        if (base === undefined && !overridden) continue
        const suggestion = !overridden && base?.node === "review" ? (base.suggestion ?? []).map((nid) => ({ nodeId: nid, title: nodeOrThrow(tree, nid).title })) : null
        out.push({ assetId: id, label: tree.label(r), overridden, suggestion: suggestion && suggestion.length > 0 ? suggestion : null })
      }
      return out
    },
    structMoveAsset: async (pluginId, providerId, assetIds, nodeId, reset) => {
      const tree = findTree(pluginId, providerId)
      if (!reset && nodeId !== null) nodeOrThrow(tree, nodeId)
      return await apply(pluginId, providerId, assetIds, (_t, ts, id) => {
        if (reset === true) return ts.overrides.delete(id)
        ts.overrides.set(id, nodeId)
        return true
      })
    },
    structAcceptSuggestion: (pluginId, providerId, assetIds) =>
      apply(pluginId, providerId, assetIds, (tree, ts, id) => {
        const base = tree.place(rec(id))
        if (ts.overrides.has(id) || base?.node !== "review") return false
        const last = base.suggestion?.[base.suggestion.length - 1]
        if (last === undefined) return false
        ts.overrides.set(id, last)
        return true
      }),
    structMergeNode: async (pluginId, providerId, fromNodeId, toNodeId) => {
      await wait()
      const tree = findTree(pluginId, providerId)
      const ts = treeState(db(), tree)
      const from = nodeOrThrow(tree, fromNodeId)
      const to = nodeOrThrow(tree, resolve(ts, toNodeId))
      if (from.id === to.id) throw err("invalid_input", "same node")
      if (from.depth !== to.depth) throw err("invalid_input", "depth differs")
      if (isUnder(tree, to.id, from.id)) throw err("invalid_input", "cycle")
      ts.merges.set(from.id, to.id)
      emit(tree)
      return { path: pathOf(tree, to), count: census(db(), tree).counts.get(to.id) ?? 0 }
    },
    structUnmergeNode: async (pluginId, providerId, fromNodeId) => {
      await wait()
      const tree = findTree(pluginId, providerId)
      const ts = treeState(db(), tree)
      if (!ts.merges.delete(fromNodeId)) throw err("not_found", "no merge")
      emit(tree)
    },
    structNodeMerges: async (pluginId, providerId, nodeId) => {
      await wait()
      const tree = findTree(pluginId, providerId)
      const ts = treeState(db(), tree)
      nodeOrThrow(tree, nodeId)
      return [...ts.merges]
        .filter(([from]) => resolve(ts, from) === nodeId)
        .map(([from]) => ({ nodeId: from, title: nodeOrThrow(tree, from).title }))
    },
    structGroupSeries: async (groupId, cursor, limit) => {
      await wait()
      if (!Number.isInteger(groupId) || groupId < 1) throw err("invalid_input", "groupId")
      if (!Number.isInteger(limit) || limit < 1 || limit > SERIES_MAX_LIMIT) throw err("invalid_input", "limit")
      let start = 0
      if (cursor !== null) {
        const m = cursor.startsWith(SERIES_CURSOR) ? /^\d+$/.exec(cursor.slice(SERIES_CURSOR.length)) : null
        if (m === null) throw err("invalid_input", "cursor")
        start = Number(m[0])
      }
      const all = seriesList(groupId)
      const begin = Math.min(start, all.length)
      const end = Math.min(begin + limit, all.length)
      return { items: all.slice(begin, end), nextCursor: end < all.length ? `${SERIES_CURSOR}${end}` : null, total: all.length }
    },
    structGroupSeriesIndex: async (groupId): Promise<SearchIndex> => {
      await wait()
      if (!Number.isInteger(groupId) || groupId < 1) throw err("invalid_input", "groupId")
      const all = seriesList(groupId)
      // 목록이 제목 키 순이라 구간은 연속이다 — 첫 등장 순서가 곧 구간 순서
      const sections: SearchIndex["sections"] = []
      for (const it of all) {
        const key = initialKey(it.title)
        const last = sections[sections.length - 1]
        if (last?.key === key) last.count++
        else sections.push({ key, label: null, count: 1 })
      }
      return { total: all.length, generation: hashOf(all.map((i) => `${i.providerId}:${i.nodeId}:${i.title}:${i.count}`).join("|")), kind: "initial", sections }
    },
    onStructChanged: async (handler) => {
      const st = stateOf(db())
      st.listeners.add(handler)
      return () => void st.listeners.delete(handler)
    },
  }
}
