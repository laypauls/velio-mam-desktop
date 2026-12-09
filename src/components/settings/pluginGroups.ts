import type { PluginEnrichmentInfo, PluginInfo, PluginShape } from "@/lib/ipc-plugin"

/** 확장(보강) 플러그인이 붙일 대상 선언 — `providers` 에 enrichment provider 가 있으면 그 첫 선언. 없으면 null(기본 구성 플러그인) */
export function enrichmentOf(plugin: PluginInfo): PluginEnrichmentInfo | null {
  return plugin.providers.find((p) => p.kind === "enrichment" && p.enrichment !== null)?.enrichment ?? null
}

/** 구성 플러그인이 만드는 노드 형태들 — structure provider 의 `shape` 선언 */
const shapesOf = (plugin: PluginInfo) => plugin.providers.flatMap((p) => (p.kind === "structure" && p.structure?.shape ? [p.structure.shape] : []))

/** 설정 목록 한 줄 — `targetName` 은 확장 플러그인이 붙는 대상 플러그인의 표시 이름, `orphanShape` 는 붙일 대상이 없는 확장의 대상 형태 */
export interface PluginRowModel {
  plugin: PluginInfo
  targetName: string | null
  orphanShape: PluginShape | null
}

/**
 * 목록을 모두 같은 카드로 펴고 `order` 오름차순(같으면 id 순)으로 정렬한다 — 새 파생 필드 없이 프론트가 계산한다.
 * 확장 플러그인의 대상은 `targetShape` 를 만드는 **켜진·정상** 구성 플러그인 중 첫 번째(기본 제공본 우선, 그다음 목록 순서).
 * 그런 구성 플러그인이 없으면 `orphanShape` 로 안내한다.
 */
export function toPluginRows(plugins: readonly PluginInfo[]): PluginRowModel[] {
  const bases = [...plugins].sort((a, b) => Number(b.origin === "bundled") - Number(a.origin === "bundled"))
  const baseFor = (shape: PluginShape) => bases.find((p) => p.enabled && p.status === "ok" && enrichmentOf(p) === null && shapesOf(p).includes(shape))
  return [...plugins]
    .sort((a, b) => a.order - b.order || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0))
    .map((plugin) => {
      const enrich = enrichmentOf(plugin)
      const base = enrich === null ? undefined : baseFor(enrich.targetShape)
      return {
        plugin,
        targetName: base?.displayName ?? null,
        orphanShape: enrich !== null && base === undefined ? enrich.targetShape : null,
      }
    })
}
