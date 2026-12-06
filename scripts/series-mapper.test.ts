// 분류: Happy / Boundary / Business rule
// series-mapper 샘플 플러그인 — 타입 선언 사본 일치, manifest·l10n 정합, 코퍼스 정확도(개발용 V8 하네스).
// 권위 있는 실행은 Rust `T-pseries-*`(실제 QuickJS 워커)이며, 이 시험은 빠른 회귀 가드다.
import { existsSync, readFileSync, readdirSync } from "node:fs"
import { join, resolve } from "node:path"
import { describe, expect, it } from "vitest"
import { MIN_CASES, TARGETS, contractViolation, runAccuracy } from "./series-mapper-accuracy.mjs"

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

  it("T-sm-01b [Business rule] d.ts 의 TMDB 계약 — meta.search 에 type 없음, 후보 type 은 노드 분류 아님, ref 는 노드 입력만, 그룹 밖 자산은 요청 없음", () => {
    const d = read(join(ROOT, "examples", "plugins", "plugin-api.d.ts"))
    const search = d.slice(d.indexOf("'meta.search': {"), d.indexOf("'meta.details': {"))
    expect(search).toContain("params: { assetId: number; query: string;")
    expect(search).not.toMatch(/type/)
    expect(d).toContain("TMDB `media_type` — 노드 분류가 아니다")
    expect(d).toContain("라이브러리 그룹에 보이지 않는 자산은 호스트가 TMDB 요청을 만들지 않는다")
    expect(d).toContain("자산마다 다른 신호를 쓰지 말 것")
    expect(d).toMatch(/'meta\.details': \{\s+params: \{ assetId: number; type: 'tv' \| 'movie'; id: number;/)
  })

  it("T-sm-02 [Happy] manifest 필드와 l10n 키가 ko/en 양쪽에 모두 있다", () => {
    const m = JSON.parse(read(join(PLUGIN, "plugin.json")))
    const ko = JSON.parse(read(join(PLUGIN, "l10n", "ko.json")))
    const en = JSON.parse(read(join(PLUGIN, "l10n", "en.json")))
    expect(m.id).toBe("app.velio.series-mapper")
    expect(m.permissions).toEqual(["asset.read.metadata", "asset.read.location", "meta.tmdb"])
    const structure: { title: string }[] = m.contributes.providers.structure
    const keys = [m.displayName, m.description, ...structure.map((s) => s.title)]
    for (const k of keys) {
      expect(ko[k], `ko:${k}`).toBeTruthy()
      expect(en[k], `en:${k}`).toBeTruthy()
    }
    expect(Object.keys(ko).sort()).toEqual(Object.keys(en).sort())
    for (const s of m.contributes.providers.structure) expect(m.activationEvents).toContain(`onProvider:${s.id}`)
  })

  it("T-sm-06 [Business rule] 구성은 `series` 하나뿐이고 `excludeClassifiedBy` 가 없으며 버전이 2.0.0 이상이다(동봉 자동 업그레이드는 버전이 오를 때만 재설치)", () => {
    const m = JSON.parse(read(join(PLUGIN, "plugin.json")))
    const structure: { id: string; excludeClassifiedBy?: unknown }[] = m.contributes.providers.structure
    expect(structure.map((x) => x.id)).toEqual(["series"])
    expect(structure[0].excludeClassifiedBy).toBeUndefined()
    expect(m.activationEvents).toEqual(["onProvider:series"])
    expect(Number(String(m.version).split(".")[0])).toBeGreaterThanOrEqual(2)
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

  it("T-sm-07 [Business rule] TMDB 허용 없음 모드(meta.status 가 granted:false·permission_denied·unknown_method)에서 코퍼스 스냅샷이 2.0.1 과 같고 `ref` 키가 없으며 호스트 호출이 예산 이내", () => {
    for (const status of ["none", "denied", "error:permission_denied"]) {
      const r = runAccuracy({ status })
      expect(r.cases, status).toBeGreaterThanOrEqual(MIN_CASES)
      expect(r.problems, status).toEqual([])
      expect(r.snapshotDiffs, status).toEqual([])
    }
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
