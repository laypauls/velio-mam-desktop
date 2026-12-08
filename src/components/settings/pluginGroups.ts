import type { PluginEnrichmentInfo, PluginInfo, PluginShape } from "@/lib/ipc-plugin"

/** 확장(보강) 플러그인이 붙일 대상 선언 — `providers` 에 enrichment provider 가 있으면 그 첫 선언. 없으면 null(기본 구성 플러그인) */
export function enrichmentOf(plugin: PluginInfo): PluginEnrichmentInfo | null {
  return plugin.providers.find((p) => p.kind === "enrichment" && p.enrichment !== null)?.enrichment ?? null
}

/** 구성 플러그인이 만드는 노드 형태들 — structure provider 의 `shape` 선언 */
const shapesOf = (plugin: PluginInfo) => plugin.providers.flatMap((p) => (p.kind === "structure" && p.structure?.shape ? [p.structure.shape] : []))

/** 설정 목록 한 줄 — `extensions` 는 이 카드 안에 묶어 보일 확장, `orphanShape` 는 붙일 대상이 없는 단독 확장 카드의 대상 형태 */
export interface PluginGroup {
  plugin: PluginInfo
  extensions: PluginInfo[]
  orphanShape: PluginShape | null
}

/**
 * 목록을 기본(구성)/확장으로 묶는다 — 새 파생 필드 없이 프론트가 계산한다(명세 §6.1).
 * 확장은 `targetShape` 를 만드는 **켜진·정상** 구성 플러그인 중 첫 번째(기본 제공본 우선, 그다음 목록 순서) 카드 아래에 묶는다.
 * 그런 구성 플러그인이 없으면 단독 카드로 두고 `orphanShape` 로 안내한다. 목록 순서는 유지한다(확장은 묶인 곳에서만 사라진다).
 */
export function groupPlugins(plugins: readonly PluginInfo[]): PluginGroup[] {
  const bases = [...plugins].sort((a, b) => Number(b.origin === "bundled") - Number(a.origin === "bundled"))
  const baseFor = (shape: PluginShape) => bases.find((p) => p.enabled && p.status === "ok" && enrichmentOf(p) === null && shapesOf(p).includes(shape))
  const nested = new Map<string, PluginInfo[]>()
  const orphan = new Map<string, PluginShape>()
  for (const plugin of plugins) {
    const enrich = enrichmentOf(plugin)
    if (enrich === null) continue
    const base = baseFor(enrich.targetShape)
    if (base === undefined) orphan.set(plugin.id, enrich.targetShape)
    else nested.set(base.id, [...(nested.get(base.id) ?? []), plugin])
  }
  const hidden = new Set([...nested.values()].flat().map((p) => p.id))
  return plugins.filter((p) => !hidden.has(p.id)).map((plugin) => ({ plugin, extensions: nested.get(plugin.id) ?? [], orphanShape: orphan.get(plugin.id) ?? null }))
}
