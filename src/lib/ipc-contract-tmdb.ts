/**
 * TMDB 메타데이터 UI ↔ Rust 코어 계약. 정본: `docs/requests/2026-12/20261205-004600-architect-tmdb-gateway-spec.md` §8.
 * Rust 쪽: `src-tauri/src/tmdb_commands.rs`·`tmdb_dto.rs`. 필드는 camelCase, 시각은 UTC Unix ms.
 * 프론트는 URL·경로·키를 보내지 않는다 — 키는 플러그인 설정 파일에만 있고 이 계약 어디에도 값이 실리지 않는다.
 */

export type TmdbMediaType = "tv" | "movie"
/** none = 아직 판단 없음(연결 행 없음) — 노드 메타 state 전용, 집계(counts)에는 없다 */
export type TmdbLinkState = "linked" | "review" | "unlinked" | "none"

export interface TmdbStatus {
  consent: { given: boolean; at: number | null }
  key: "set" | "empty" | "invalidFormat" | "rejected"
  network: "ok" | "offline" | "rateLimited" | "paused"
  rateLimitedUntil: number | null
  counts: { linked: number; review: number; unlinked: number; queued: number; deferred: number; outOfScope: number; failed: number }
  budgetExceeded: boolean
  cache: { entries: number; images: number; imageBytes: number }
}

export interface TmdbKeyCheck {
  result: "ok" | "rejected" | "missing" | "invalidFormat" | "offline" | "unavailable"
}

export interface TmdbNodeMeta {
  nodeId: number
  state: TmdbLinkState
  origin: "auto" | "user" | null
  mediaType: TmdbMediaType | null
  tmdbId: number | null
  /** state=linked|review 이고 상세 캐시가 있을 때 */
  title: string | null
  originalTitle: string | null
  year: number | null
  /** `mamplugin` 이미지 id (linked 이고 포스터가 있을 때만) — URL 은 `pluginImageUrl(pluginId, imageId)` */
  posterImageId: string | null
  /** 상세·포스터를 받는 중이거나 대기 */
  pending: boolean
  /** 2단 노드면 시즌 번호 */
  season: number | null
}

export interface TmdbEpisode {
  episode: number
  name: string
  airDate: string | null
  /** 이 노드 소속 자산 중 이 회차가 있는가 */
  local: boolean
}

export interface TmdbNodeDetail extends TmdbNodeMeta {
  overview: string | null
  genres: string[]
  rating: number | null
  voteCount: number | null
  /** ≤ 10 */
  cast: string[]
  seasons: { season: number; name: string; episodeCount: number }[]
  /** 2단 노드 또는 시즌 1개짜리 작품 (≤ 400) */
  episodes: TmdbEpisode[] | null
  stale: boolean
}

export interface TmdbSearchItem {
  tmdbId: number
  mediaType: TmdbMediaType
  title: string
  originalTitle: string
  year: number | null
  originCountry: string[]
}

/** ≤ 20 */
export interface TmdbSearchResult {
  items: TmdbSearchItem[]
}

export interface TmdbLinkTarget {
  mediaType: TmdbMediaType
  tmdbId: number
}

export interface TmdbClearResult {
  deletedEntries: number
  deletedImages: number
}

export interface TmdbRetryResult {
  requeued: number
}

/** `tmdb://changed` — 캐시·포스터·연결 변경(플러그인당 최대 1회/초) */
export interface TmdbChanged {
  pluginId: string
}

export const TMDB_CHANGED_EVENT = "tmdb://changed"

/** `tmdb_node_meta` 한 번에 보낼 수 있는 노드 수 상한 */
export const TMDB_NODE_META_MAX = 500

/** 권한 문자열 — 이 권한을 선언한 플러그인만 TMDB 카드·트리 포스터를 쓴다 */
export const TMDB_PERMISSION = "meta.tmdb"
