// Categories: Boundary (T-ui-ipc-enrich-01 TS contract vs the shared fixture) / Validation (T-ui-enrich-07 new keys in all 6 locales, tmdbEnrichment helper)
import { describe, expect, it } from "vitest"
import fixtureJson from "../../src-tauri/src/plugin_ipc_fixture.json"
import ko from "@/i18n/locales/ko.json"
import { errorKey, isCommandError } from "@/lib/errors"
import { tmdbEnrichment } from "@/lib/enrichment"
import type { EnrichmentRef, PluginErrorCode, PluginInfo, PluginStructureInfo, StructSeriesItem, StructTreeInfo } from "@/lib/ipc-contract-plugin"

const fx = fixtureJson as unknown as {
  errorCodes: PluginErrorCode[]
  pluginInfo: PluginInfo
  pluginInfoExtension: PluginInfo
  structTreeInfo: StructTreeInfo
  structTreeInfoTmdb: StructTreeInfo
  structSeriesItem: StructSeriesItem
  structSeriesItemPlain: StructSeriesItem
  structSeriesPage: { items: StructSeriesItem[] }
}

/** 컴파일 타임 완전성 — 계약에 필드가 생기면 이 리터럴이 깨진다 */
const REF_KEYS = { pluginId: 1, source: 1 } satisfies Record<keyof EnrichmentRef, 1>
const STRUCTURE_KEYS = { maxDepth: 1, minMembers: 1, minConfidence: 1, usesSiblings: 1, shape: 1 } satisfies Record<keyof PluginStructureInfo, 1>
const keysOf = (o: object) => Object.keys(o).sort()

describe("enrichment contract fixture", () => {
  it("T-ui-ipc-enrich-01 [Boundary] the shared fixture has the new enrichments / enrichment / shape fields and no metaSource", () => {
    // Arrange
    const trees = [fx.structTreeInfo, fx.structTreeInfoTmdb]
    const series = [fx.structSeriesItem, fx.structSeriesItemPlain, ...fx.structSeriesPage.items]
    // Assert: 트리·카드는 enrichments 배열(metaSource 없음), 항목은 {pluginId, source}
    for (const x of [...trees, ...series]) {
      expect("metaSource" in x).toBe(false)
      expect(Array.isArray(x.enrichments)).toBe(true)
      for (const e of x.enrichments) {
        expect(keysOf(e)).toEqual(keysOf(REF_KEYS))
        expect(e.source).toBe("tmdb")
      }
    }
    expect(fx.structTreeInfo.enrichments).toEqual([])
    expect(fx.structTreeInfoTmdb.enrichments).toEqual([{ pluginId: "app.velio.tmdb", source: "tmdb" }])
    // 보강 플러그인 id 는 노드 소유자와 다르다(분리된 구성)
    expect(fx.structSeriesItem.pluginId).not.toBe(fx.structSeriesItem.enrichments[0].pluginId)
    // provider: 모든 provider 가 enrichment 키를 가진다(구성은 null, 보강만 값)
    for (const p of [...fx.pluginInfo.providers, ...fx.pluginInfoExtension.providers]) expect("enrichment" in p).toBe(true)
    const ext = fx.pluginInfoExtension.providers[0]
    expect(ext).toMatchObject({ kind: "enrichment", structure: null, enrichment: { targetShape: "series", source: "tmdb" } })
    expect(keysOf(ext.enrichment ?? {})).toEqual(["source", "targetShape"])
    // 구성 provider 의 structure 는 shape 를 가진다
    const tv = fx.pluginInfo.providers.find((p) => p.kind === "structure")
    expect(keysOf(tv?.structure ?? {})).toEqual(keysOf(STRUCTURE_KEYS))
    expect(tv?.structure?.shape).toBe("series")
    expect(tv?.enrichment).toBeNull()
  })

  it("T-ui-ipc-enrich-01b [Validation] enrichment_conflict is in the fixture's error codes and is a known CommandError that maps to errors.enrichment_conflict", () => {
    // Arrange
    const err = { code: "enrichment_conflict", message: "m" }
    // Assert
    expect(fx.errorCodes).toContain("enrichment_conflict")
    expect(isCommandError(err)).toBe(true)
    expect(errorKey(err)).toBe("errors.enrichment_conflict")
    expect((ko.errors as Record<string, string>).enrichment_conflict).toBeTruthy()
  })

  it("T-ui-enrich-08 [Boundary] tmdbEnrichment returns the enrichment plugin id, null without a tmdb entry or for empty/absent input (legacy: may equal the tree plugin)", () => {
    // Assert
    expect(tmdbEnrichment(fx.structTreeInfoTmdb.enrichments)).toBe("app.velio.tmdb")
    expect(tmdbEnrichment(fx.structTreeInfo.enrichments)).toBeNull()
    expect(tmdbEnrichment(undefined)).toBeNull()
    expect(tmdbEnrichment([{ pluginId: "app.velio.series-mapper", source: "tmdb" }])).toBe("app.velio.series-mapper")
  })
})

type Json = Record<string, unknown>
const PACKS = import.meta.glob<Json>("../../src-tauri/locales/*.json", { import: "default", eager: true })
const NEW_KEYS = ["errors.enrichment_conflict", "settings.plugins.order", "settings.plugins.extensions.target", "settings.plugins.extensions.noTarget"]
const REMOVED_KEYS = ["settings.plugins.role.extension", "settings.plugins.extensions.heading"]
const lookup = (root: Json, key: string): unknown => key.split(".").reduce<unknown>((n, part) => (typeof n === "object" && n !== null ? (n as Json)[part] : undefined), root)

describe("enrichment locale keys", () => {
  it("T-ui-enrich-07 [Validation] every new key exists as a non-empty string in ko and in all five bundled language packs, and keeps its placeholders ({{shape}} / {{name}} / {{order}}); the removed badge/heading keys are gone", () => {
    // Arrange
    const packs = Object.entries(PACKS).map(([path, json]) => [/([^/]+)\.json$/.exec(path)?.[1] ?? path, json] as const)
    // Assert: 6개 로케일 (ko + de/en/es/fr/ja)
    expect(packs.map(([name]) => name).sort()).toEqual(["de", "en", "es", "fr", "ja"])
    for (const [name, json] of [["ko", ko as Json] as const, ...packs]) {
      for (const key of NEW_KEYS) {
        const v = lookup(json, key)
        expect(typeof v === "string" && v.length > 0, `${name}: ${key}`).toBe(true)
      }
      expect(lookup(json, "settings.plugins.extensions.noTarget"), name).toContain("{{shape}}")
      expect(lookup(json, "settings.plugins.extensions.target"), name).toContain("{{name}}")
      expect(lookup(json, "settings.plugins.order"), name).toContain("{{order}}")
      for (const key of REMOVED_KEYS) expect(lookup(json, key), `${name}: ${key}`).toBeUndefined()
    }
  })
})
