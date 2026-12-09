import type { EnrichmentRef, PluginInfo, StructSeriesItem, StructTreeInfo } from "@/lib/ipc-plugin"
import type { TmdbNodeDetail, TmdbNodeMeta, TmdbStatus } from "@/lib/ipc-tmdb"

/** TMDB 화면 시험 공용 표본 — 계약(`ipc-contract-tmdb.ts`)의 모양과 같다. 키 값은 어디에도 없다. */

/** 보강(확장) 플러그인 — 동의·키·캐시·포스터 이미지의 주인 */
export const TMDB_PLUGIN = "app.velio.tmdb"
/** 구성(기본) 플러그인 — 노드·연결의 소유자 */
export const SERIES_PLUGIN = "app.velio.series-mapper"
/** 구성 트리·시리즈 카드에 붙는 TMDB 보강 */
export const tmdbRef = (pluginId: string = TMDB_PLUGIN): EnrichmentRef => ({ pluginId, source: "tmdb" })

export const structTree = (patch: Partial<StructTreeInfo> = {}): StructTreeInfo => ({
  pluginId: SERIES_PLUGIN, providerId: "series", title: "시리즈", pluginName: "시리즈 정리", maxDepth: 2, classified: 3, unclassified: 0, review: 0, unprocessed: 0, rootCount: 3, excludedBy: [], enrichments: [],
  ...patch,
})

export const seriesItem = (patch: Partial<StructSeriesItem> = {}): StructSeriesItem => ({
  pluginId: SERIES_PLUGIN, providerId: "series", nodeId: 100, title: "시리즈", count: 1, coverAssetId: null, enrichments: [],
  ...patch,
})

export const tmdbStatus: TmdbStatus = {
  consent: { given: true, at: Date.UTC(2026, 11, 5, 3) },
  key: "set",
  network: "ok",
  rateLimitedUntil: null,
  counts: { linked: 1204, review: 37, unlinked: 112, queued: 3, deferred: 2, outOfScope: 7, failed: 0 },
  budgetExceeded: false,
  cache: { entries: 2410, images: 1180, imageBytes: 38 * 1024 * 1024 },
}

export const noConsentStatus: TmdbStatus = { ...tmdbStatus, consent: { given: false, at: null }, key: "empty", counts: { ...tmdbStatus.counts, linked: 0, review: 0, unlinked: 0 } }

export const nodeMeta = (patch: Partial<TmdbNodeMeta> & { nodeId: number }): TmdbNodeMeta => ({
  state: "none",
  origin: null,
  mediaType: null,
  tmdbId: null,
  title: null,
  originalTitle: null,
  year: null,
  posterImageId: null,
  pending: false,
  season: null,
  ...patch,
})

export const nodeDetail = (patch: Partial<TmdbNodeDetail> & { nodeId: number }): TmdbNodeDetail => ({
  ...nodeMeta(patch),
  overview: null,
  genres: [],
  rating: null,
  voteCount: null,
  cast: [],
  seasons: [],
  episodes: null,
  stale: false,
  ...patch,
})

/** `meta.tmdb` 를 선언했지만 TMDB 동의 전이라 허용되지 않은 플러그인 — 동의 전 기본 상태 */
export const tmdbPluginNotGranted = (patch: Partial<PluginInfo> = {}): PluginInfo => tmdbPlugin({ granted: [], ...patch })

/** 구성(기본) 플러그인 — 형태 `series` 를 만드는 provider 1개. 동봉본 */
export function basePlugin(patch: Partial<PluginInfo> = {}): PluginInfo {
  return tmdbPlugin({
    id: SERIES_PLUGIN,
    displayName: "시리즈 정리",
    description: "파일·폴더 이름으로 시리즈 트리를 만듭니다.",
    enabled: true,
    permissions: [],
    granted: [],
    providers: [{ id: "series", title: "시리즈", kind: "structure", assetKinds: ["video"], fileExtension: null, structure: { maxDepth: 2, minMembers: 1, minConfidence: 0.6, usesSiblings: true, shape: "series" }, enrichment: null }],
    origin: "bundled",
    order: 100,
    ...patch,
  })
}

/** `meta.tmdb` 를 선언하고 TMDB 동의로 허용된 확장(보강) 플러그인 — 보강 provider `tmdb`(형태 series → 원천 tmdb) 1개(전체 실행 버튼 1개) */
export function tmdbPlugin(patch: Partial<PluginInfo> = {}): PluginInfo {
  return {
    id: TMDB_PLUGIN,
    version: "1.0.0",
    displayName: "TMDB 메타데이터",
    description: "라이브러리 그룹의 시리즈·영화에 포스터·줄거리·출연 정보를 붙입니다.",
    status: "ok",
    enabled: false,
    unsigned: true,
    permissions: ["meta.tmdb"],
    granted: ["meta.tmdb"],
    commands: [],
    providers: [{ id: "tmdb", title: "TMDB", kind: "enrichment", assetKinds: [], fileExtension: null, structure: null, enrichment: { targetShape: "series", source: "tmdb" } }],
    installedAt: 1,
    workerAvailable: true,
    scope: { mode: "all" },
    origin: "user",
    bundledAvailable: false,
    retiredInto: null,
    mergeNotice: null,
    order: 200,
    ...patch,
  }
}
