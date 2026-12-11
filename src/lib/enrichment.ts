import type { EnrichmentRef } from "@/lib/ipc-contract-plugin"

/**
 * 트리·시리즈 카드의 보강 중 TMDB 를 가진 플러그인 id — 없으면 null(보강 없음·동의 전).
 * 이 id 는 동의·키·캐시·**포스터 이미지**의 주인이다. 노드 소유자(구성 플러그인)와 다를 수 있고, 레거시(구성 플러그인이 직접 TMDB 를 가진 경우)는 같다 —
 * 같다고도 다르다고도 가정하지 말 것. 노드 단위 command(`tmdb_node_meta` 등)는 계속 노드 소유자 id 로 부른다.
 */
export function tmdbEnrichment(enrichments: readonly EnrichmentRef[] | undefined): string | null {
  return enrichments?.find((e) => e.source === "tmdb")?.pluginId ?? null
}
