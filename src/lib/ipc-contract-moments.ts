/**
 * 장면 검색(자막 구간) 계약 — `docs/requests/2026-11/20261129-131343-architect-moment-search-design.md` §3.
 * 규칙은 `ipc-contract.ts` 와 같다 (snake_case command, camelCase serde, 실패 시 CommandError).
 * Rust 정본: `crates/mam-core/src/query/moment_types.rs`.
 */
import type { AssetSummary, SearchFilters } from "./ipc-contract"
import type { SearchMode } from "./ipc-contract-ai"

export type MomentMedia = "all" | "video" | "audio"
export type MomentSort = "relevance" | "fileName" | "capturedAt"
export type MomentSource = "subtitle" | "scene" | "approx"

export interface MomentScope {
  media: MomentMedia
  excludedFolderIds: number[]
}

export interface MomentSearchRequest {
  query: string
  scope: MomentScope
  /** `mediaTypes` 는 비어야 하고 `folder` 는 null — 범위는 `scope` 가 정한다 */
  filters: SearchFilters
  sort: MomentSort
  mode?: SearchMode
  momentMinMs?: number | null
  momentMaxMs?: number | null
  /** 페이지당 파일 묶음 수 1..=100 */
  limit: number
  cursor?: string | null
}

export interface MomentFrameRef {
  kind: "scene" | "strip"
  index: number
}

export interface MomentHit {
  assetId: number
  startMs: number
  endMs: number
  source: MomentSource
  /** 자막 구간이면 항상 값이 있다 — 검색 분석기 기준 NFKC 정규화 문자열 */
  text: string | null
  /** `text` 안 UTF-16 [시작, 끝) */
  highlights: [number, number][]
  frame?: MomentFrameRef
}

export interface MomentPage {
  /** 묶음 순서 → 묶음 안 시각 오름차순 */
  items: MomentHit[]
  /** 이 페이지의 묶음 순서 그대로 */
  assets: AssetSummary[]
  /** 병합 후 장면 수 (상위 1,000 히트 기준) */
  total: number
  totalFiles: number
  /** 원시 히트가 1,000개에 걸림 */
  totalIsCapped: boolean
  nextCursor: string | null
  tookMs: number
  degraded?: boolean
}

export interface MomentCoverageRequest {
  scope: MomentScope
  filters: SearchFilters
}

export interface MomentCoverage {
  subtitled: number
  total: number
}

export type SubtitleExportFormat = "srt" | "vtt"

export interface SubtitleExportResult {
  bytesWritten: number
  insideManagedFolder: boolean
}

/** 페이지당 파일 묶음 수 상한·최대 설정 최근 검색 수 (서버와 같은 값) */
export const MOMENT_MAX_PAGE_FILES = 100
export const MAX_SCENE_RECENT = 8

export interface MomentsApi {
  searchMoments(req: MomentSearchRequest): Promise<MomentPage> // search_moments { req } — invalid_input(빈·긴 질의, limit, mediaTypes·folder 지정, 낡은 커서), index_not_ready
  momentCoverage(req: MomentCoverageRequest): Promise<MomentCoverage> // moment_coverage { req }
  /** export_subtitle { assetId, format, path } — 관리 폴더 안 같은 이름 파일은 invalid_input, 없는 전사 not_found */
  exportSubtitle(assetId: number, format: SubtitleExportFormat, path: string): Promise<SubtitleExportResult>
}
