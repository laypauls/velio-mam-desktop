import { invoke } from "@tauri-apps/api/core"
import { listen, type UnlistenFn } from "@tauri-apps/api/event"
import {
  TMDB_CHANGED_EVENT,
  type TmdbChanged,
  type TmdbClearResult,
  type TmdbKeyCheck,
  type TmdbLinkTarget,
  type TmdbNodeDetail,
  type TmdbNodeMeta,
  type TmdbRetryResult,
  type TmdbSearchResult,
  type TmdbStatus,
} from "./ipc-contract-tmdb"

export { TMDB_CHANGED_EVENT, TMDB_NODE_META_MAX, TMDB_PERMISSION } from "./ipc-contract-tmdb"
export type * from "./ipc-contract-tmdb"

/** 동의·키·네트워크·집계·캐시 상태 */
export function tmdbStatus(pluginId: string): Promise<TmdbStatus> {
  return invoke<TmdbStatus>("tmdb_status", { pluginId })
}

/** TMDB 전송 동의 저장·철회. 철회는 캐시·포스터·요청·자동 연결을 지운다(고정 연결은 유지) */
export function tmdbSetConsent(pluginId: string, given: boolean): Promise<TmdbStatus> {
  return invoke<TmdbStatus>("tmdb_set_consent", { pluginId, given })
}

/** 키 확인 — 동의 뒤에만 가능(`meta_consent_required`). 결과 자체는 값으로 돌아온다 */
export function tmdbCheckKey(pluginId: string): Promise<TmdbKeyCheck> {
  return invoke<TmdbKeyCheck>("tmdb_check_key", { pluginId })
}

/** 노드 연결 메타(요청 순서) — nodeIds 1..=500 */
export function tmdbNodeMeta(pluginId: string, providerId: string, nodeIds: number[]): Promise<TmdbNodeMeta[]> {
  return invoke<TmdbNodeMeta[]>("tmdb_node_meta", { pluginId, providerId, nodeIds })
}

/** 노드 상세(줄거리·출연·회차) */
export function tmdbNodeDetail(pluginId: string, providerId: string, nodeId: number): Promise<TmdbNodeDetail> {
  return invoke<TmdbNodeDetail>("tmdb_node_detail", { pluginId, providerId, nodeId })
}

/** 연결 변경 Dialog 의 검색(TV·영화 통합) — 사용자가 누를 때만 호출한다(입력 중 자동 검색 없음) */
export function tmdbSearch(pluginId: string, query: string): Promise<TmdbSearchResult> {
  return invoke<TmdbSearchResult>("tmdb_search", { pluginId, query })
}

/** 사용자 고정 연결(target) 또는 "연결 없음"(null) */
export function tmdbSetLink(pluginId: string, providerId: string, nodeId: number, target: TmdbLinkTarget | null): Promise<TmdbNodeMeta> {
  return invoke<TmdbNodeMeta>("tmdb_set_link", { pluginId, providerId, nodeId, target })
}

/** 고정을 지우고 자동 판단으로 되돌린다 */
export function tmdbResetLink(pluginId: string, providerId: string, nodeId: number): Promise<TmdbNodeMeta> {
  return invoke<TmdbNodeMeta>("tmdb_reset_link", { pluginId, providerId, nodeId })
}

export function tmdbClearCache(pluginId: string): Promise<TmdbClearResult> {
  return invoke<TmdbClearResult>("tmdb_clear_cache", { pluginId })
}

export function tmdbRetryFailed(pluginId: string): Promise<TmdbRetryResult> {
  return invoke<TmdbRetryResult>("tmdb_retry_failed", { pluginId })
}

/** TMDB 페이지를 기본 브라우저로 연다 — URL 은 호스트가 조립한다 */
export function tmdbOpenPage(pluginId: string, providerId: string, nodeId: number): Promise<void> {
  return invoke<void>("tmdb_open_page", { pluginId, providerId, nodeId })
}

/** `tmdb://changed` 구독. 반환 함수로 해제한다 */
export function onTmdbChanged(handler: (change: TmdbChanged) => void): Promise<UnlistenFn> {
  return listen<TmdbChanged>(TMDB_CHANGED_EVENT, (e) => handler(e.payload))
}
