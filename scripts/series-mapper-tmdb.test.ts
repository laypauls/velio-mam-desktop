// 분류: Happy / Boundary / Validation / Business rule / External
// series-mapper 3.0.0 의 TMDB 연결 — manifest·l10n·설정 템플릿 정합, `meta.status` 게이트(권한 없음 = `ref` 키 없음), 매칭 규칙(E3·E7), 호스트 계약(`meta.search` params·`ref` 모양).
// tmdb-mapper 1.0.2 의 시험을 이식한 것이다(P3, 20261206-210701-series-tmdb-merge). 개발용 V8 하네스(합성 TMDB 응답, 실호출 0건)이며 권위 있는 QuickJS 실행은 Rust 측 시험이다.
import { existsSync, readFileSync } from "node:fs"
import { join, resolve } from "node:path"
import { describe, expect, it } from "vitest"
import { MAX_HOST_CALLS, MIN_CASES, TARGETS, TMDB_DIR, loadPlugin, refViolation, runCorpusParity, runTmdbCases, stripRefs } from "./tmdb-mapper-accuracy.mjs"

const ROOT = resolve(__dirname, "..")
const PLUGIN = join(ROOT, "bundled-plugins", "series-mapper")
const read = (p: string) => readFileSync(p, "utf8").replace(/\r\n/g, "\n")
const readJson = (p: string) => JSON.parse(read(p))

type Cand = { id: number; type: string; title: string; originalTitle: string; voteCount?: number; popularity?: number }
const cand = (type: string, id: number, title: string, votes = 100, original = title): Cand => ({ id, type, title, originalTitle: original, voteCount: votes, popularity: 1 })
type Fx = Record<string, Record<string, unknown[]>>
const fx = (ko: Record<string, unknown[]>, en: Record<string, unknown[]> = {}): Fx => ({ "ko-KR": ko, "en-US": en })
const file = (fileName: string, relPath = fileName) => ({ fileName, relPath, sizeBytes: 1610612736, siblings: [{ fileName, sizeBytes: 1610612736, mediaType: "video" }] })

/** 플러그인 인스턴스를 만들고 `run(input, settings)` 로 자산 하나를 처리한다. `status` = `meta.status` 응답(기본 granted) */
function setup(fixtures: Fx = fx({}), mode = "fixture", status = "granted") {
  const p = loadPlugin(TMDB_DIR, mode, fixtures)
  p.state.status = status
  const run = (input: ReturnType<typeof file>, settings: Record<string, unknown> = {}) => {
    p.state.input = input
    p.state.settings = settings
    p.state.searches = []
    return p.run() as any
  }
  return { ...p, run }
}

describe("series-mapper 3.0.0 — TMDB 패키지", () => {
  it("T-smtmdb-15 [Business rule] manifest: 구성은 `series` 하나·제목 \"시리즈\" 유지, meta.tmdb·settings·secrets 선언, 버전 3.0.0", () => {
    const m = readJson(join(PLUGIN, "plugin.json"))
    const structure = m.contributes.providers.structure
    expect(m.id).toBe("app.velio.series-mapper")
    expect(m.version).toBe("3.0.0")
    expect(structure.map((s: { id: string }) => s.id)).toEqual(["series"])
    expect(structure[0]).toEqual({ id: "series", title: "provider.series", assetKinds: ["video"], maxDepth: 2, minMembers: 1, minConfidence: 0.6, usesSiblings: true })
    expect(m.activationEvents).toEqual(["onProvider:series"])
    expect(m.permissions).toEqual(["asset.read.metadata", "asset.read.location", "meta.tmdb"])
    expect(m.settings).toBe("settings.json")
    expect(m.secrets).toEqual(["tmdbApiKey"])
  })

  it("T-smtmdb-17 [Happy] l10n ko/en 키 일치·TMDB 선택 안내, 설정 템플릿(기존 키 + TMDB 6키·비밀 항목 빈 문자열·동의/평문 안내), README 필수 항목, 이식한 시험 데이터 존재", () => {
    const ko = readJson(join(PLUGIN, "l10n", "ko.json"))
    const en = readJson(join(PLUGIN, "l10n", "en.json"))
    expect(ko["plugin.name"]).toBe("시리즈 정리")
    expect(ko["provider.series"]).toBe("시리즈")
    expect(en["provider.series"]).toBe("Series")
    expect(ko["plugin.description"]).toContain("TMDB")
    expect(en["plugin.description"]).toContain("TMDB")
    expect(Object.keys(ko).sort()).toEqual(Object.keys(en).sort())
    const settings = read(join(PLUGIN, "settings.json"))
    expect(settings).toContain("동의")
    expect(settings).toContain("평문")
    expect(settings).toContain("연도는 보내지 않습니다")
    expect(settings).toMatch(/"tmdbApiKey": "",/)
    for (const key of ["aliases", "extraNoise", "extraGenericFolders", "language", "minConfidence", "excludeTitlePatterns", "excludeFolders", "episodeTitles"]) expect(settings).toContain(`"${key}"`)
    const readme = read(join(PLUGIN, "README.md"))
    for (const needle of ["평문", "백업", "그룹", "연도", "단독 영화", "excludeFolders", "plugin-data\\app.velio.series-mapper\\settings.json", "uses TMDB and the TMDB APIs but is not endorsed, certified, or otherwise approved by TMDB."]) {
      expect(readme, needle).toContain(needle)
    }
    for (const f of ["test/tmdb/corpus/tmdb-cases.json", "test/tmdb/fixtures/tmdb/multi-tv.json", "test/tmdb/snapshots/tmdb-cases.json"]) {
      expect(existsSync(join(PLUGIN, f)), f).toBe(true)
    }
  })

  it("T-smtmdb-10 [Business rule] plugin-api.d.ts 사본이 examples 원본과 같고 `meta.status` 를 선언한다", () => {
    const a = read(join(ROOT, "examples", "plugins", "plugin-api.d.ts"))
    expect(read(join(PLUGIN, "plugin-api.d.ts"))).toBe(a)
    expect(a).toContain("'meta.status'")
  })
})

describe("series-mapper — `meta.status` 게이트 (TMDB 허용 여부)", () => {
  const names = ["Harbor.Lights.S01E02.mkv", "Starfall (2019).mkv", "ABP-123.mkv", "Memory.S02E05.mkv"]
  const fixtures = fx({ "harbor lights": [cand("tv", 11, "Harbor Lights")], starfall: [cand("movie", 7, "Starfall")], memory: [cand("tv", 1, "Memory", 900)] })

  it("T-smtmdb-20 [Business rule] 허용 안 됨(granted:false)·unknown_method·permission_denied → `ref` 키가 전혀 없고 검색 0, 출력은 허용된 출력에서 ref 만 뺀 것과 같다", () => {
    const granted = setup(fixtures)
    const expected = names.map((n) => stripRefs(granted.run(file(n))))
    for (const status of ["denied", "none", "error:permission_denied"]) {
      const t = setup(fixtures, "fixture", status)
      const outs = names.map((n) => t.run(file(n)))
      expect(outs.map((o) => stripRefs(o)), status).toEqual(expected)
      for (const o of outs) expect(JSON.stringify(o), status).not.toContain('"ref"')
      expect(t.state.searches, status).toHaveLength(0)
    }
  })

  it("T-smtmdb-21 [Business rule] 허용된 상태에서는 같은 입력이 ref 를 가진다(게이트 ON 확인) — 코드형 제목은 `ref: null`", () => {
    const t = setup(fixtures)
    expect(t.run(file(names[0])).path[0].ref).toEqual({ source: "tmdb", type: "tv", id: 11 })
    expect(t.run(file(names[2])).path[0].ref).toBeNull()
    expect(refViolation(t.run(file(names[3])))).toBeNull()
  })

  it("T-smtmdb-22 [Boundary] `meta.status` 는 호출당 1회, 결과가 없거나(구성 밖) 제외 폴더면 부르지 않고, 그 밖의 오류는 던진다", () => {
    const t = setup(fixtures)
    t.state.statusCalls = 0
    t.run(file(names[0]))
    expect(t.state.statusCalls).toBe(1)
    t.run(file("Harbor.Lights.S01E02.mkv", "Personal/Harbor.Lights.S01E02.mkv"), { excludeFolders: ["personal"] })
    expect(t.state.statusCalls).toBe(1)
    t.run(file("sample.mkv"))
    expect(t.state.statusCalls).toBe(1)
    const broken = setup(fixtures, "fixture", "error:internal")
    expect(() => broken.run(file(names[0]))).toThrow()
  })

  it("T-smtmdb-23 [Business rule] 허용 안 됨이면 제외 제목에도 `ref: null` 을 내지 않는다(권한 없이 ref 키를 내면 호스트가 기록 전체를 거부한다)", () => {
    const t = setup(fixtures, "fixture", "denied")
    const out = t.run(file("개인 기록 S01E01.mkv"), { excludeTitlePatterns: ["^개인"] })
    expect("ref" in out.path[0] || "ref" in out.path[1] || "ref" in out).toBe(false)
    const abp = t.run(file("ABP-123.mkv"))
    expect("ref" in abp.path[0]).toBe(false)
  })
})

describe("series-mapper TMDB — 매칭 규칙", () => {
  it("T-smtmdb-01 [Happy] 정확 일치 → 1회 검색으로 linked, 한국어 응답에 영어 제목이 없으면 en-US 재검색 후 linked(유형 1)", () => {
    // Arrange
    const t = setup(fx({ "harbor lights": [cand("tv", 11, "Harbor Lights")], "midnight orchard": [cand("tv", 22, "한밤의 과수원", 50, "한밤의 과수원")] }, { "midnight orchard": [cand("tv", 22, "Midnight Orchard", 50, "한밤의 과수원")] }))
    // Act
    const exact = t.run(file("Harbor.Lights.S01E02.mkv"))
    const exactCalls = t.state.searches.length
    const retried = t.run(file("Midnight.Orchard.S01E01.mkv"))
    // Assert
    expect(exact.path[0].ref).toEqual({ source: "tmdb", type: "tv", id: 11 })
    expect(exactCalls).toBe(1)
    expect(retried.path[0].ref).toEqual({ source: "tmdb", type: "tv", id: 22 })
    expect(t.state.searches.map((s: { language?: string }) => s.language)).toEqual([undefined, "en-US"])
  })

  it("T-smtmdb-02 [Business rule] 코드형·excludeTitlePatterns → `ref: null`·검색 0, excludeFolders → `ref` 전부 생략·검색 0, 잘못된 패턴은 무시", () => {
    const t = setup(fx({ "trip notes": [cand("tv", 5, "Trip Notes")] }))
    for (const name of ["ABP-123.mkv", "FC2-PPV-1234567.mkv", "heyzo 1234.mkv", "1pon 010120_001.mkv"]) {
      const out = t.run(file(name))
      expect(out?.path[0].ref, name).toBeNull()
      expect(t.state.searches, name).toHaveLength(0)
    }
    const user = t.run(file("개인 기록 S01E01.mkv"), { excludeTitlePatterns: ["(", "^개인"] })
    expect(user.path[0].ref).toBeNull()
    expect(user.path[1].ref).toBeUndefined()
    expect(t.state.searches).toHaveLength(0)
    const folder = t.run(file("Trip.Notes.S01E01.mkv", "Personal/2023/Trip.Notes.S01E01.mkv"), { excludeFolders: ["personal"] })
    expect("ref" in folder.path[0] || "ref" in folder.path[1] || "ref" in folder).toBe(false)
    expect(t.state.searches).toHaveLength(0)
    // 제외 폴더 밖이면 같은 제목이 조회된다
    const outside = t.run(file("Trip.Notes.S01E01.mkv", "Family/Trip.Notes.S01E01.mkv"), { excludeFolders: ["personal"] })
    expect(outside.path[0].ref).toEqual({ source: "tmdb", type: "tv", id: 5 })
  })

  it("T-smtmdb-03 [Boundary] 점수 0.9 → linked, 0.8·0.7 → 확인 필요, 0.6 → 연결 없음, minConfidence 설정이 경계를 옮긴다, 포함 관계는 확인 필요", () => {
    // q = abcdefghijk(11자, bigram 10개). 후보는 앞 N개 bigram 만 공유해 Dice = N/10
    const titles: Record<string, string> = { s90: "abcdefghijz", s80: "abcdefghizz", s70: "abcdefghzzz", s60: "abcdefgzzzz" }
    const ref = (title: string, settings: Record<string, unknown> = {}) => {
      const tt = setup(fx({ abcdefghijk: [cand("movie", 1, title)] }))
      return tt.run(file("abcdefghijk (2020).mkv"), settings).path[0].ref
    }
    expect(ref(titles.s90)).toEqual({ source: "tmdb", type: "movie", id: 1 })
    expect(ref(titles.s80)).toEqual({ source: "tmdb", type: "movie", id: 1, review: true })
    expect(ref(titles.s70)).toEqual({ source: "tmdb", type: "movie", id: 1, review: true })
    expect(ref(titles.s60)).toBeNull()
    expect(ref(titles.s80, { minConfidence: 0.8 })).toEqual({ source: "tmdb", type: "movie", id: 1 })
    expect(ref(titles.s70, { minConfidence: 0.8 })).toEqual({ source: "tmdb", type: "movie", id: 1, review: true })
    // 0.6 은 바닥(포함) — minConfidence 를 0.6 이하로 낮추면 연결, 0.6 미만(0.5)은 설정과 무관하게 연결하지 않는다
    expect(ref(titles.s60, { minConfidence: 0 })).toEqual({ source: "tmdb", type: "movie", id: 1 })
    expect(ref("abcdefzzzzz", { minConfidence: 0 })).toBeNull()
    // 포함 관계: 질의가 후보 제목 안에 있으면 0.7~0.8 → 확인 필요
    const contained = setup(fx({ starfall: [cand("movie", 7, "Starfall Rising Tide Saga")] }))
    expect(contained.run(file("Starfall (2019).mkv")).path[0].ref).toEqual({ source: "tmdb", type: "movie", id: 7, review: true })
  })

  it("T-smtmdb-04 [Business rule] 동명(0.9 이상 둘 이상, TV·영화 섞어서) → 투표 수 최대 + review, 하나뿐이면 linked, 투표 동률은 결정적", () => {
    const same = setup(fx({ memory: [cand("tv", 1, "Memory", 120), cand("movie", 2, "Memory", 900), cand("movie", 3, "Memory Lane", 5000)] }))
    const out = same.run(file("Memory.S01E01.mkv"))
    expect(out.path[0].ref).toEqual({ source: "tmdb", type: "movie", id: 2, review: true })
    const single = setup(fx({ memory: [cand("tv", 1, "Memory", 120), cand("movie", 3, "Memory Lane", 5000)] }))
    expect(single.run(file("Memory.S01E01.mkv")).path[0].ref).toEqual({ source: "tmdb", type: "tv", id: 1 })
    const tie = setup(fx({ crash: [cand("movie", 9, "Crash", 10), cand("tv", 9, "Crash", 10), cand("tv", 4, "Crash", 10)] }))
    expect(tie.run(file("Crash (2004).mkv")).path[0].ref).toEqual({ source: "tmdb", type: "tv", id: 4, review: true })
    // 부가 영상 접미 → 부모 작품으로 검색, 항상 확인 필요
    const extra = setup(fx({ "달빛 정원": [cand("tv", 8, "달빛 정원")] }))
    expect(extra.run(file("달빛 정원 비하인드 S01E01.mkv")).path[0].ref).toEqual({ source: "tmdb", type: "tv", id: 8, review: true })
    expect(extra.state.searches[0].query).toBe("달빛 정원")
  })

  it("T-smtmdb-05 [External] unavailable·bad_request·permission_denied·not_found → 던지지 않고 ref 생략, en-US 재검색이 unavailable 이어도 생략, 설정 오류는 기본값", () => {
    for (const mode of ["unavailable", "error:bad_request", "error:permission_denied", "error:not_found"]) {
      const t = setup(fx({}), mode)
      const out = t.run(file("Harbor.Lights.S01E02.mkv"))
      expect(out.path[0].key, mode).toBe("harborlights")
      expect("ref" in out.path[0], mode).toBe(false)
      expect(out.path[1].ref, mode).toEqual({ source: "tmdb", season: 1 }) // 시즌 번호는 이름에서 뽑은 값 — 연결 판단 전에도 붙는다
    }
    // 한국어는 낮은 점수 히트, en-US 는 미스 → 판단을 미루고 ref 생략(호스트가 en-US 를 받은 뒤 다시 처리)
    const retryMiss = setup(fx({ "salt road": [cand("tv", 3, "소금길", 10, "소금길")] }))
    retryMiss.state.unavailableLanguages = ["en-US"]
    const partial = retryMiss.run(file("Salt.Road.S01E01.mkv"))
    expect("ref" in partial.path[0]).toBe(false)
    expect(retryMiss.state.searches.map((s: { language?: string }) => s.language)).toEqual([undefined, "en-US"])
    // 설정 오류: settings.get 실패, 잘못된 값 → 기본값(minConfidence 0.9, 앱 언어, 패턴 없음, 회차 정보 사용)
    const bad = setup(fx({ "harbor lights": [cand("tv", 11, "Harbor Lights")] }))
    bad.state.settingsError = "unknown_method"
    expect(bad.run(file("Harbor.Lights.S01E02.mkv")).path[0].ref).toEqual({ source: "tmdb", type: "tv", id: 11 })
    bad.state.settingsError = null
    const garbage = bad.run(file("Harbor.Lights.S01E02.mkv"), { language: "xx-XX", minConfidence: "high", excludeTitlePatterns: ["(", 5, "x".repeat(300)], excludeFolders: "all", episodeTitles: "yes" })
    expect(garbage.path[0].ref).toEqual({ source: "tmdb", type: "tv", id: 11 })
    expect(bad.state.searches[0]).not.toHaveProperty("language")
    expect(garbage.path[1].ref).toEqual({ source: "tmdb", season: 1 })
  })

  it("T-smtmdb-06 [Business rule] E7: 같은 1단 key 의 회차 10개·제목 파일·속편·연도 파일 → 모두 같은 path[0].ref (자산 신호를 쓰지 않음)", () => {
    const t = setup(fx({ starfall: [cand("tv", 41, "Starfall", 300), cand("movie", 42, "Starfall", 900)] }))
    const names = [
      ...Array.from({ length: 10 }, (_, i) => `Starfall.S01E${String(i + 1).padStart(2, "0")}.mkv`),
      "Starfall (2019).mkv",
      "Starfall 2 (2021).mkv",
      "Starfall.mkv",
    ]
    const refs = names.map((n) => JSON.stringify(t.run(file(n)).path[0].ref))
    expect(new Set(refs).size).toBe(1)
    expect(JSON.parse(refs[0])).toEqual({ source: "tmdb", type: "movie", id: 42, review: true })
  })

  it("T-smtmdb-07 [Business rule] 노드 key·제목·라벨은 파서 값만 — TMDB 제목이 경로·라벨에 들어가지 않는다", () => {
    const t = setup(fx({ "harbor lights": [cand("tv", 11, "Harbor Lights", 100, "Port Tenebrae")] }))
    const out = t.run(file("Harbor.Lights.S01E02.mkv"))
    expect(out.path[0]).toMatchObject({ key: "harborlights", title: "Harbor Lights" })
    expect(JSON.stringify(stripRefs(out))).not.toContain("Port Tenebrae")
    expect(out.label).toBe("S01E02")
  })

  it("T-smtmdb-08 [Validation] ID 태그 `[tmdbid-1399]` → 검색 0, ref {tv,1399}, key `tmdb:1399`, imdb·tvdb 태그는 검색으로", () => {
    const t = setup(fx({ "harbor lights": [cand("tv", 11, "Harbor Lights")] }))
    const out = t.run(file("Harbor.Lights.S01E01 [tmdbid-1399].mkv"))
    expect(out.path[0].key).toBe("tmdb:1399")
    expect(out.path[0].ref).toEqual({ source: "tmdb", type: "tv", id: 1399 })
    expect(t.state.searches).toHaveLength(0)
    const imdb = t.run(file("Harbor.Lights.S01E01 [imdbid-tt1234567].mkv"))
    expect(imdb.path[0].key).toBe("imdb:tt1234567")
    expect(imdb.path[0].ref).toEqual({ source: "tmdb", type: "tv", id: 11 })
    expect(t.state.searches).toHaveLength(1)
    // 범위 밖 id 는 직접 연결하지 않고 검색으로 넘긴다
    const huge = t.run(file("Harbor.Lights.S01E01 [tmdbid-99999999999].mkv"))
    expect(huge.path[0].ref?.id).not.toBe(99999999999)
  })

  it("T-smtmdb-11 [Business rule] 단독 영화 1편 폴더 → 제목 1단 노드(minMembers 1), 영화 후보면 type movie·시즌 ref 없음, 코드형 단독 영화는 ref null·검색 0", () => {
    const t = setup(fx({ "the last lantern": [cand("movie", 77, "The Last Lantern", 400)] }))
    const out = t.run(file("The Last Lantern (2020).mkv", "Movies/The Last Lantern (2020)/The Last Lantern (2020).mkv"))
    expect(out.path).toHaveLength(1)
    expect(out.path[0].ref).toEqual({ source: "tmdb", type: "movie", id: 77 })
    expect(out.ref).toBeUndefined()
    expect(t.state.searches).toHaveLength(1)
    const code = t.run(file("SSNI-456.mkv"))
    expect(code.path[0].ref).toBeNull()
    expect(t.state.searches).toHaveLength(0)
  })

  it("T-smtmdb-12 [Validation] 방어: person·type 없음·알 수 없는 type·잘못된 id 후보는 점수에 들어가지 않는다(인물 id 저장 금지)", () => {
    const person = { id: 900001, type: "person", title: "Harbor Lights", originalTitle: "Harbor Lights", voteCount: 99999, popularity: 99 }
    const bad = [person, { id: 5, title: "Harbor Lights" }, { id: 6, type: "collection", title: "Harbor Lights" }, cand("tv", 0, "Harbor Lights"), cand("tv", 1.5, "Harbor Lights"), cand("tv", 2147483648, "Harbor Lights"), null, "x"]
    const withGood = setup(fx({ "harbor lights": [...bad, cand("movie", 12, "Harbor Lights", 10)] }))
    expect(withGood.run(file("Harbor Lights (2020).mkv")).path[0].ref).toEqual({ source: "tmdb", type: "movie", id: 12 })
    const onlyBad = setup(fx({ "harbor lights": bad }))
    const out = onlyBad.run(file("Harbor Lights (2020).mkv"))
    expect(out.path[0].ref).toBeNull()
    expect(JSON.stringify(out)).not.toContain("900001")
  })

  it("T-smtmdb-13 [Validation] meta.search params 키는 정확히 {assetId, query, language?} — type 없음, query 는 100자 이하·경로 모양 없음, 언어 설정은 그대로 전달", () => {
    const t = setup(fx({}))
    const keySets = new Set<string>()
    const inputs: [ReturnType<typeof file>, Record<string, unknown>][] = [
      [file("Harbor.Lights.S01E02.mkv"), {}],
      [file("Harbor.Lights.S01E02.mkv"), { language: "ja-JP" }],
      [file("월화드라마 일밤 2부 S01E01.mkv"), { language: "en-US" }],
      [file("A.Very." + "Long.".repeat(40) + "Title.S01E01.mkv"), {}],
      [file("Re_Zero (2020).mkv"), {}],
    ]
    for (const [f, s] of inputs) {
      t.run(f, s)
      for (const p of t.state.searches as Record<string, unknown>[]) {
        keySets.add(Object.keys(p).sort().join(","))
        expect(p.assetId).toBe(1)
        expect(typeof p.query).toBe("string")
        expect([...(p.query as string)].length).toBeLessThanOrEqual(100)
        expect(p.query as string).not.toMatch(/[\\/]/)
      }
    }
    expect([...keySets].sort()).toEqual(["assetId,language,query", "assetId,query"])
    expect(keySets.has("assetId,query,type")).toBe(false)
    t.run(file("Harbor.Lights.S01E02.mkv"), { language: "ja-JP" })
    expect(t.state.searches[0]).toEqual({ assetId: 1, query: "Harbor Lights", language: "ja-JP" })
  })

  it("T-smtmdb-14 [Business rule] 영화 후보 → path[1].ref·자산 ref 생략(회차 경로여도), TV 후보 → 시즌·회차 ref, episodeTitles false 면 둘 다 없음", () => {
    const movie = setup(fx({ memory: [cand("movie", 2, "Memory", 900)] }))
    const m = movie.run(file("Memory.S02E05.mkv"))
    expect(m.path).toHaveLength(2)
    expect(m.path[0].ref).toEqual({ source: "tmdb", type: "movie", id: 2 })
    expect("ref" in m.path[1]).toBe(false)
    expect("ref" in m).toBe(false)
    expect(refViolation(m)).toBeNull()
    const tv = setup(fx({ memory: [cand("tv", 1, "Memory", 900)] }))
    const v = tv.run(file("Memory.S02E05.mkv"))
    expect(v.path[1].ref).toEqual({ source: "tmdb", season: 2 })
    expect(v.ref).toEqual({ source: "tmdb", season: 2, episode: 5 })
    expect(refViolation(v)).toBeNull()
    const off = tv.run(file("Memory.S02E05.mkv"), { episodeTitles: false })
    expect("ref" in off.path[1] || "ref" in off).toBe(false)
  })

  it("T-smtmdb-19 [Business rule] 동명(현지화 제목 동일): 원제가 달라 점수는 1건만 0.9 이상이어도 같은 현지화 제목 후보가 있으면 투표 수 최대 + review, 제목이 다르면 단독 linked, en-US 재검색 뒤에도 동일", () => {
    // Arrange — 2026-12-06 실응답(/search/multi ko-KR "Cowboy Bebop") 축약
    const bebop = [
      cand("tv", 84469, "카우보이 비밥", 506, "Cowboy Bebop"),
      cand("movie", 525191, "COWBOY BEBOP PV 2021", 3, "COWBOY BEBOP PV 2021"),
      cand("tv", 30991, "카우보이 비밥", 2089, "カウボーイビバップ"),
      cand("movie", 11299, "카우보이 비밥: 천국의 문", 1200, "カウボーイビバップ 天国の扉"),
    ]
    const same = setup(fx({ "cowboy bebop": bebop }))
    // Act
    const out = same.run(file("Cowboy Bebop - 01.mkv"))
    // Assert
    expect(out.path[0].ref).toEqual({ source: "tmdb", type: "tv", id: 30991, review: true })
    expect(same.state.searches).toHaveLength(1)
    // 음성 — 현지화 제목이 서로 다르면(영화 부제 포함) 동명이 아니다: 1건만 0.9 이상 → review 없이 linked
    const distinct = setup(fx({ "cowboy bebop": [bebop[0], bebop[1], bebop[3]] }))
    expect(distinct.run(file("Cowboy Bebop - 01.mkv")).path[0].ref).toEqual({ source: "tmdb", type: "tv", id: 84469 })
    // en-US 재검색 경로 — ko 응답은 저점수, en 응답의 제목이 같은 두 후보 → 투표 수 최대 + review
    const retry = setup(
      fx(
        { "salt road": [cand("tv", 3, "소금길", 10, "소금길")] },
        { "salt road": [cand("tv", 3, "Salt Road", 10, "소금길"), cand("tv", 4, "Salt Road", 700, "염로")] },
      ),
    )
    expect(retry.run(file("Salt.Road.S01E01.mkv")).path[0].ref).toEqual({ source: "tmdb", type: "tv", id: 4, review: true })
    expect(retry.state.searches.map((s: { language?: string }) => s.language)).toEqual([undefined, "en-US"])
  })
})

describe("series-mapper TMDB — 합성 코퍼스·허용 없음 동등", () => {
  it("T-smtmdb-09 [Business rule] 합성 코퍼스: TV high ≥ 85%, 자동 연결 오연결 ≤ 1/40, 기대 100% 일치, 스냅샷·계약 위반 없음, 제외 사례 검색 0 (실데이터 수치 아님)", () => {
    const r = runTmdbCases()
    expect(r.cases).toBeGreaterThanOrEqual(MIN_CASES)
    expect(r.problems).toEqual([])
    expect(r.failures).toEqual([])
    expect(r.snapshotDiffs).toEqual([])
    const m = r.metrics
    expect(m.auto / m.scored).toBeGreaterThanOrEqual(TARGETS.tvHigh)
    expect((m.auto - m.autoRight) / m.auto).toBeLessThanOrEqual(TARGETS.mislinkRate)
    expect(m.noCallOk).toBe(m.noCallTotal)
    expect(m.persons).toBeGreaterThan(0) // 합성 응답에 person 이 섞여 있다
  })

  it("T-smtmdb-16 [Business rule] series-mapper 코퍼스 전체에서(허용 vs 허용 안 됨) 경로·sort·label·confidence 가 같고, 같은 key 의 ref 가 하나이며, 호스트 호출이 예산 이내", () => {
    const r = runCorpusParity()
    expect(r.cases).toBeGreaterThanOrEqual(150)
    expect(r.problems).toEqual([])
    expect(r.mismatches).toEqual([])
    expect(r.inconsistent).toEqual([])
    expect(r.inconsistentSeasons).toEqual([])
    expect(r.linked).toBeGreaterThan(0)
    expect(r.maxCalls).toBeLessThanOrEqual(MAX_HOST_CALLS)
  })

  it("T-smtmdb-18 [Business rule] 히트 메모: 같은 질의는 한 번만 묻고, stale 응답은 기억하지 않으며, 설정이 바뀌면 비운다", () => {
    const total = loadPlugin(TMDB_DIR, "fixture", fx({ "harbor lights": [cand("tv", 11, "Harbor Lights")] }))
    total.state.input = file("Harbor.Lights.S01E01.mkv")
    total.run()
    total.run()
    expect(total.state.searches).toHaveLength(1)
    total.state.settings = { minConfidence: 0.5 }
    total.run()
    expect(total.state.searches).toHaveLength(2)
    const stale = loadPlugin(TMDB_DIR, "fixture", fx({ "harbor lights": [cand("tv", 11, "Harbor Lights")] }))
    stale.state.input = file("Harbor.Lights.S01E01.mkv")
    stale.state.stale = true
    stale.run()
    stale.run()
    expect(stale.state.searches).toHaveLength(2)
  })
})
