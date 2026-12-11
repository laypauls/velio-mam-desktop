// 분류: Happy / Boundary / Business rule
// series-mapper 샘플 플러그인 — 타입 선언 사본 일치, manifest·l10n 정합, 코퍼스 정확도(개발용 V8 하네스).
// 권위 있는 실행은 Rust `T-pseries-*`(실제 QuickJS 워커)이며, 이 시험은 빠른 회귀 가드다.
import { existsSync, readFileSync, readdirSync } from "node:fs"
import { join, resolve } from "node:path"
import { describe, expect, it } from "vitest"
import { MIN_CASES, TARGETS, contractViolation, loadPlugin, runAccuracy, runBaseline } from "./series-mapper-accuracy.mjs"

const ROOT = resolve(__dirname, "..")
const PLUGIN = join(ROOT, "bundled-plugins", "series-mapper")
const read = (p: string) => readFileSync(p, "utf8").replace(/\r\n/g, "\n")

describe("series-mapper 번들 플러그인", () => {
  it("T-sm-01 [Business rule] 번들 플러그인마다 둔 plugin-api.d.ts 사본이 examples 원본과 바이트 단위로 같다(series-mapper 포함, 새 번들 플러그인은 자동으로 대상)", () => {
    const a = read(join(ROOT, "examples", "plugins", "plugin-api.d.ts"))
    const bundled = join(ROOT, "bundled-plugins")
    const copies = readdirSync(bundled)
      .map((d) => join(bundled, d, "plugin-api.d.ts"))
      .filter((f) => existsSync(f))
    expect(copies.map((f) => f.replace(bundled, "")).some((f) => f.includes("series-mapper"))).toBe(true)
    for (const f of copies) expect(read(f), f).toBe(a)
  })

  it("T-sm-01b [Business rule] d.ts 의 TMDB·보강 계약 — meta.search 에 type 없음·노드 범위(assetId 없음)와 자산 범위, 후보 type 은 노드 분류 아님, ref 는 deprecated, attrs·보강 provider 선언, 그룹 밖 자산은 요청 없음", () => {
    const d = read(join(ROOT, "examples", "plugins", "plugin-api.d.ts"))
    const search = d.slice(d.lastIndexOf("/**", d.indexOf("'meta.search': {")), d.indexOf("'meta.details': {")) // 설명 주석 + 선언
    expect(search).toContain("params: MamMetaScope<{ query: string; language?: MamMetaLanguage }>")
    expect(search).toContain("노드 범위")
    expect(search).toContain("`assetId` 가 있으면 `bad_request`")
    expect(d).toContain("type MamMetaScope<P> = P | (P & { assetId: number });")
    expect(search).not.toMatch(/type:/)
    expect(d).toContain("TMDB `media_type` — 노드 분류가 아니다")
    expect(d).toContain("라이브러리 그룹에 보이지 않는 자산은 호스트가 TMDB 요청을 만들지 않는다")
    expect(d).toContain("자산마다 다른 신호를 쓰지 말 것")
    expect(d).toMatch(/'meta\.details': \{\s+params: MamMetaScope<\{ type: 'tv' \| 'movie'; id: number; language\?: MamMetaLanguage \}>/)
    // 4.0 계약: 구성 attrs(권한 불필요)·보강 provider 입출력·ref/meta.status deprecated 표시
    expect(d).toContain("type MamSeriesSeasonAttrs = { season: number };")
    expect(d).toContain("type MamSeriesEpisodeAttrs = { season: number; episode?: number };")
    expect(d).toContain("attrs?: MamSeriesSeasonAttrs | null;")
    expect(d).toContain("attrs?: MamSeriesEpisodeAttrs | null;")
    expect(d).toContain("kind: 'enrichment';")
    expect(d).toContain("node: { key: string; title: string; depth: 1; attrs: Record<string, number | string> };")
    expect(d).toContain("type MamEnrichmentResult = { link?: MamEnrichmentLink | null; seasons?: boolean } | null | void | undefined;")
    expect(d).toContain("@deprecated apiVersion 1 호환(3.x 사본)")
    expect(d).toContain("새 플러그인은 쓰지 말 것(제거는 apiVersion 2 때)")
  })

  it("T-sm-02 [Happy] manifest 필드와 l10n 키가 ko/en 양쪽에 모두 있다", () => {
    const m = JSON.parse(read(join(PLUGIN, "plugin.json")))
    const ko = JSON.parse(read(join(PLUGIN, "l10n", "ko.json")))
    const en = JSON.parse(read(join(PLUGIN, "l10n", "en.json")))
    expect(m.id).toBe("app.velio.series-mapper")
    expect(m.permissions).toEqual(["asset.read.metadata", "asset.read.location"]) // 4.0: meta.tmdb 는 보강 플러그인(app.velio.tmdb)으로
    expect(m.secrets).toBeUndefined()
    const structure: { title: string }[] = m.contributes.providers.structure
    const keys = [m.displayName, m.description, ...structure.map((s) => s.title)]
    for (const k of keys) {
      expect(ko[k], `ko:${k}`).toBeTruthy()
      expect(en[k], `en:${k}`).toBeTruthy()
    }
    expect(Object.keys(ko).sort()).toEqual(Object.keys(en).sort())
    for (const s of m.contributes.providers.structure) expect(m.activationEvents).toContain(`onProvider:${s.id}`)
  })

  it("T-sm-06 [Business rule] 구성은 `series` 하나뿐(shape `series`)이고 `excludeClassifiedBy`·보강 선언이 없으며 버전이 2.0.0 이상이다(동봉 자동 업그레이드는 버전이 오를 때만 재설치)", () => {
    const m = JSON.parse(read(join(PLUGIN, "plugin.json")))
    const structure: { id: string; excludeClassifiedBy?: unknown }[] = m.contributes.providers.structure
    expect(structure.map((x) => x.id)).toEqual(["series"])
    expect(structure[0]).toEqual({ id: "series", title: "provider.series", assetKinds: ["video"], maxDepth: 2, minMembers: 1, minConfidence: 0.6, usesSiblings: true, shape: "series" })
    expect(m.contributes.providers.enrichment).toBeUndefined()
    expect(m.activationEvents).toEqual(["onProvider:series"])
    expect(Number(String(m.version).split(".")[0])).toBeGreaterThanOrEqual(2)
  })

  it("T-sm-09 [Business rule] 버전 가드: plugin.json 은 4.0.0·`engines.mam >=0.2.0`(앱 0.2.0 과 같은 변경) 이고, README 변경 내역에 4.0.0 이 확정 항목으로 있다(초안 표지 없음)", () => {
    const m = JSON.parse(read(join(PLUGIN, "plugin.json")))
    expect(m.version).toBe("4.0.0")
    expect(m.engines).toEqual({ mam: ">=0.2.0" })
    const readme = read(join(PLUGIN, "README.md"))
    expect(readme).toContain("- **4.0.0** (앱 0.2.0")
    expect(readme).not.toContain("초안")
    expect(readme).not.toContain("버전 표기 주의")
  })

  it("T-sm-10 [Business rule] 설정 템플릿은 파서 키 3개(aliases·extraNoise·extraGenericFolders)만 — TMDB 키는 app.velio.tmdb 로 옮겨졌다", () => {
    const settings = read(join(PLUGIN, "settings.json"))
    for (const key of ["aliases", "extraNoise", "extraGenericFolders"]) expect(settings).toContain(`"${key}"`)
    for (const gone of ["tmdbApiKey", "language", "minConfidence", "excludeTitlePatterns", "excludeFolders", "episodeTitles"]) expect(settings, gone).not.toContain(`"${gone}"`)
    const main = read(join(PLUGIN, "main.js"))
    for (const gone of ["meta.status", "meta.search", "meta.details", "tmdbApiKey", "TMDB_RULES"]) expect(main.split("\n").filter((l) => !/^\s*(\/\/|\/\*|\*)/.test(l)).join("\n"), gone).not.toContain(gone)
  })

  it("T-sm-03 [Boundary] 동봉 제외 대상(test/)은 있고 설치 대상 3종(plugin.json·main.js·l10n)이 갖춰져 있다", () => {
    for (const f of ["plugin.json", "main.js", "README.md", "l10n/ko.json", "l10n/en.json", "test/corpus"]) {
      expect(existsSync(join(PLUGIN, f)), f).toBe(true)
    }
  })

  it("T-sm-05 [Validation] 하네스의 출력 계약 검사가 호스트 검증 위반(깊이·key 길이·제어 문자·실수 sort·신뢰도)을 잡는다", () => {
    const ok = { path: [{ key: "a", title: "A" }], sort: 1, confidence: 0.5 }
    expect(contractViolation(ok, 1)).toBeNull()
    expect(contractViolation(null, 1)).toBeNull()
    expect(contractViolation({ ...ok, path: [...ok.path, { key: "b", title: "B" }] }, 1)).toBe("path length")
    expect(contractViolation({ ...ok, path: [{ key: "k".repeat(129), title: "A" }] }, 1)).toBe("key")
    expect(contractViolation({ ...ok, path: [{ key: "a", title: "A\u0007" }] }, 1)).toBe("title")
    expect(contractViolation({ ...ok, sort: 1.5 }, 1)).toBe("sort")
    expect(contractViolation({ ...ok, sort: 1_000_000_000 }, 1)).toBe("sort")
    expect(contractViolation({ ...ok, confidence: 1.2 }, 1)).toBe("confidence")
    expect(contractViolation({ ...ok, extra: 1 }, 1)).toBe("unknown field")
  })

  it("T-sm-08 [Business rule] 3.0.0 게이트: 코퍼스 전체에서 `attrs` 를 뺀 출력이 3.0.0(TMDB 권한 없음) 출력과 key·title·sort·label·confidence 까지 같고, `attrs` 는 시즌 경로에만·노드 key 의 시즌 번호와 같게 붙는다", () => {
    // 3.0.0 출력은 test/baseline-3.0.0/ 에 얼려 둔 것(스냅샷과 달리 --update 로 다시 쓰지 않는다) — 사용자 DB 의 연결·수정이 노드 key 로 이어진다
    const r = runBaseline()
    expect(r.files).toBe(8)
    expect(r.cases).toBeGreaterThanOrEqual(MIN_CASES)
    expect(r.diffs).toEqual([])
    expect(r.attrsProblems).toEqual([])
    expect(r.attrsCases).toBeGreaterThan(0)
  })

  it("T-sm-07 [Business rule] 어떤 호스트 모드에서도 `ref` 키가 없고 `meta.*`·`meta.status` 호출이 없으며(허용 3개 메서드만) 호스트 호출이 예산(3) 이내, attrs 는 동의·권한과 무관하게 항상 붙는다", () => {
    const r = runAccuracy()
    expect(r.cases).toBeGreaterThanOrEqual(MIN_CASES)
    expect(r.problems).toEqual([]) // ref 키·허용 밖 호스트 메서드·호출 예산·출력 계약 위반이 모두 problems 로 모인다
    // 직접 확인: S01E03 은 attrs 를 갖고, 영화·회차 없는 이름은 갖지 않는다
    const { handlers, state } = loadPlugin()
    const run = (fileName: string) => {
      state.current = { fileName, relPath: fileName, sizeBytes: 1610612736, siblings: [{ fileName, sizeBytes: 1610612736, mediaType: "video" }] }
      state.methods.clear()
      return handlers.series({ assetId: 1, kind: "structure", revision: 1 })
    }
    const ep = run("Harbor.Lights.S02E05.mkv")
    expect(ep.path[1].attrs).toEqual({ season: 2 })
    expect(ep.attrs).toEqual({ season: 2, episode: 5 })
    expect(JSON.stringify(ep)).not.toContain('"ref"')
    expect([...state.methods].sort()).toEqual(["asset.get", "asset.siblings", "settings.get"])
    const noSeason = run("Harbor.Lights.E05.mkv")
    expect(noSeason.path).toHaveLength(1)
    expect(noSeason.attrs).toBeUndefined()
    const movie = run("Starfall (2019).mkv")
    expect(movie.path).toHaveLength(1)
    expect(movie.attrs).toBeUndefined()
    // 범위 밖 시즌(1000 초과)은 attrs 를 내지 않는다 — 시즌 번호는 이름 정규식이 2자리까지라 직접 만들 수 없으므로 하네스 계약 검사로 확인
    expect(contractViolation({ path: [{ key: "a", title: "A" }, { key: "s01", title: "S", attrs: { season: 1001 } }], sort: 1, attrs: { season: 1 } }, 2)).toBe("node attrs shape")
    expect(contractViolation({ path: [{ key: "a", title: "A" }], sort: 1, attrs: { season: 1, episode: 10001 } }, 2)).toBe("asset attrs shape")
    expect(contractViolation({ path: [{ key: "a", title: "A", attrs: { season: 1 } }], sort: 1 }, 2)).toBe("node attrs position")
    expect(contractViolation({ path: [{ key: "a", title: "A", ref: null }], sort: 1 }, 2)).toBe("ref")
  })

  it("T-sm-04[Business rule] 코퍼스가 목표 정확도를 만족하고 스냅샷·출력 계약 위반이 없다", () => {
    const r = runAccuracy()
    expect(r.cases).toBeGreaterThanOrEqual(MIN_CASES)
    expect(r.problems).toEqual([])
    expect(r.snapshotDiffs).toEqual([])
    for (const [k, target] of Object.entries(TARGETS)) {
      const c = r.fields[k]
      expect(c.ok / c.total, `${k} ${c.ok}/${c.total}`).toBeGreaterThanOrEqual(target)
    }
  })
})
