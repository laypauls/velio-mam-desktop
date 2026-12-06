import type { PluginInfo } from "@/lib/ipc-plugin"
import type { TmdbNodeDetail, TmdbNodeMeta, TmdbStatus } from "@/lib/ipc-tmdb"

/** TMDB 화면 시험 공용 표본 — 계약(`ipc-contract-tmdb.ts`)의 모양과 같다. 키 값은 어디에도 없다. */

export const TMDB_PLUGIN = "app.velio.tmdb-mapper"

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

/** `meta.tmdb` 를 선언하고 TMDB 동의로 허용된 플러그인 — 구성 provider `series` 1개(전체 실행 버튼 1개) */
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
    providers: [{ id: "series", title: "시리즈 (TMDB)", kind: "structure", assetKinds: ["video"], fileExtension: null, structure: { maxDepth: 2, minMembers: 1, minConfidence: 0.6, usesSiblings: true } }],
    installedAt: 1,
    workerAvailable: true,
    scope: { mode: "all" },
    origin: "user",
    bundledAvailable: false,
    retiredInto: null,
    mergeNotice: null,
    ...patch,
  }
}
