import { create } from "zustand"
import type { SearchFilters } from "@/lib/ipc-contract"
import type { MomentMedia, MomentSort } from "@/lib/ipc-contract-moments"
import { DEFAULT_FILTERS } from "./search"

export interface SceneSelection {
  assetId: number
  startMs: number
}

/**
 * 장면 검색 화면의 상태(저장 안 함). 라이브러리 검색(`useSearchStore`)과 완전히 분리 — 검색어·필터가 서로 섞이지 않는다.
 * 최근 검색은 설정 `sceneRecentSearches` 에 저장되므로(`useSceneRecent`) 여기에 두지 않는다.
 * `mode` 는 없다 — 장면 검색은 항상 키워드(요청에 `mode` 생략). 화면 검색(C 단계)이 생기면 추가한다.
 */
interface ScenesState {
  /** 디바운스를 거쳐 확정된 질의 */
  query: string
  media: MomentMedia
  /** 검색에서 뺀 관리 폴더 id */
  excludedFolderIds: number[]
  /** `mediaTypes`·`folder` 는 항상 기본값 — 범위는 media·excludedFolderIds 가 정한다 */
  filters: SearchFilters
  momentMinMs: number | null
  momentMaxMs: number | null
  sort: MomentSort
  selected: SceneSelection | null
  /** 장면을 모두 펼친 파일(assetId) */
  expanded: number[]
  setQuery: (query: string) => void
  setMedia: (media: MomentMedia) => void
  toggleFolder: (folderId: number) => void
  patchFilters: (patch: Partial<SearchFilters>) => void
  setMomentRange: (min: number | null, max: number | null) => void
  resetFilters: () => void
  setSort: (sort: MomentSort) => void
  select: (selected: SceneSelection | null) => void
  toggleExpanded: (assetId: number) => void
}

export const useScenesStore = create<ScenesState>()((set) => ({
  query: "",
  media: "all",
  excludedFolderIds: [],
  filters: DEFAULT_FILTERS,
  momentMinMs: null,
  momentMaxMs: null,
  sort: "relevance",
  selected: null,
  expanded: [],
  setQuery: (query) => set((s) => (s.query === query ? s : { query, selected: null, expanded: [] })),
  setMedia: (media) => set((s) => (s.media === media ? s : { media, selected: null, expanded: [] })),
  toggleFolder: (id) =>
    set((s) => ({
      excludedFolderIds: s.excludedFolderIds.includes(id) ? s.excludedFolderIds.filter((x) => x !== id) : [...s.excludedFolderIds, id],
      selected: null,
      expanded: [],
    })),
  patchFilters: (patch) => set((s) => ({ filters: { ...s.filters, ...patch, mediaTypes: [], folder: null }, selected: null, expanded: [] })),
  setMomentRange: (momentMinMs, momentMaxMs) => set({ momentMinMs, momentMaxMs, selected: null, expanded: [] }),
  resetFilters: () => set({ filters: DEFAULT_FILTERS, momentMinMs: null, momentMaxMs: null, selected: null, expanded: [] }),
  setSort: (sort) => set((s) => (s.sort === sort ? s : { sort, selected: null, expanded: [] })),
  select: (selected) => set({ selected }),
  toggleExpanded: (id) => set((s) => ({ expanded: s.expanded.includes(id) ? s.expanded.filter((x) => x !== id) : [...s.expanded, id] })),
}))

/** 장면 필터 활성 개수 — 기본값과 다른 항목 수(장면 길이는 한 항목) */
export function sceneFilterCount(s: Pick<ScenesState, "filters" | "momentMinMs" | "momentMaxMs">): number {
  const f = s.filters
  let n = 0
  if (!f.includeOffline) n++
  if (f.includeMissing) n++
  if (f.favoritesOnly) n++
  if (f.ratingMin !== null || f.ratingMax !== null) n++
  if (f.capturedFrom !== null || f.capturedTo !== null) n++
  if (f.sizeMin !== null || f.sizeMax !== null) n++
  if (f.durationMinMs !== null || f.durationMaxMs !== null) n++
  if (s.momentMinMs !== null || s.momentMaxMs !== null) n++
  return n
}
