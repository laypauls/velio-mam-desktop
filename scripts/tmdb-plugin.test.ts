// 분류: Happy / Boundary / Validation / Business rule / External
// tmdb 1.0.0 보강 플러그인 — manifest·l10n·설정 템플릿 정합, 노드 단위 입력(자산 접근·`meta.status`·`assetId` 없음), 매칭 규칙(E3·E7), 반환 계약(`{}` / `{link:null}` / `{link}` / `seasons:false`).
// series-mapper 3.0.0 의 TMDB 시험(T-smtmdb-*)을 이식한 것이다(P3, 20261208-205807-plugin-architecture-enrichment-plan). 개발용 V8 하네스(합성 TMDB 응답, 실호출 0건)이며 권위 있는 QuickJS 실행은 Rust 측 시험이다.
import { existsSync, readFileSync } from "node:fs"
import { join, resolve } from "node:path"
import { describe, expect, it } from "vitest"
import { loadPlugin as loadSeries } from "./series-mapper-accuracy.mjs"
import { MAX_HOST_CALLS, MIN_CASES, TARGETS, loadPlugin, resultViolation, runCorpusChain, runTmdbCases } from "./tmdb-plugin-accuracy.mjs"

const ROOT = resolve(__dirname, "..")
const PLUGIN = join(ROOT, "bundled-plugins", "tmdb")
const read = (p: string) => readFileSync(p, "utf8").replace(/\r\n/g, "\n")
const readJson = (p: string) => JSON.parse(read(p))

type Cand = { id: number; type: string; title: string; originalTitle: string; voteCount?: number; popularity?: number }
const cand = (type: string, id: number, title: string, votes = 100, original = title): Cand => ({ id, type, title, originalTitle: original, voteCount: votes, popularity: 1 })
type Fx = Record<string, Record<string, unknown[]>>
const fx = (ko: Record<string, unknown[]>, en: Record<string, unknown[]> = {}): Fx => ({ "ko-KR": ko, "en-US": en })
/** 노드 입력 — 키는 제목에서 만든다(구성 플러그인의 key 규칙과 같은 모양) */
const node = (title: string, key = title.toLowerCase().replace(/[^\p{L}\p{N}]+/gu, "")) => ({ key, title })

/** 플러그인 인스턴스를 만들고 `run(node, settings)` 로 노드 하나를 처리한다 */
function setup(fixtures: Fx = fx({}), mode = "fixture") {
  const p = loadPlugin(mode, fixtures)
  const run = (n: { key: string; title: string; attrs?: object }, settings: Record<string, unknown> = {}) => {
    p.state.settings = settings
    p.state.searches = []
    return p.run(n) as any
  }
  return { ...p, run }
}
const tv = (id: number, extra: Record<string, unknown> = {}) => ({ link: { source: "tmdb", type: "tv", id, ...extra } })

describe("tmdb 번들 플러그인 — 패키지", () => {
  it("T-tmdbp-01 [Business rule] manifest: 보강 provider 하나(series·tmdb), meta.tmdb·settings·secrets 선언, 구성 권한 없음, 버전 1.0.1", () => {
    const m = readJson(join(PLUGIN, "plugin.json"))
    expect(m.apiVersion).toBe(1)
    expect(m.id).toBe("app.velio.tmdb")
    expect(m.version).toBe("1.0.1")
    expect(m.engines).toEqual({ mam: ">=0.2.0" }) // 앱 0.2.0 과 같은 변경
    expect(m.permissions).toEqual(["meta.tmdb"])
    expect(m.settings).toBe("settings.json")
    expect(m.secrets).toEqual(["tmdbApiKey"])
    expect(m.activationEvents).toEqual(["onProvider:tmdb"])
    expect(m.contributes.providers).toEqual({ enrichment: [{ id: "tmdb", title: "provider.tmdb", targetShape: "series", source: "tmdb" }] })
    expect(m.contributes.providers.structure).toBeUndefined()
  })

  it("T-tmdbp-02 [Happy] l10n ko/en 키 일치·manifest 키 존재, 설정 템플릿(5키·비밀 항목 빈 문자열·동의/평문 안내·excludeFolders 없음), README 필수 항목, 이식한 시험 데이터 존재", () => {
    const m = readJson(join(PLUGIN, "plugin.json"))
    const ko = readJson(join(PLUGIN, "l10n", "ko.json"))
    const en = readJson(join(PLUGIN, "l10n", "en.json"))
    for (const k of [m.displayName, m.description, m.contributes.providers.enrichment[0].title]) {
      expect(ko[k], `ko:${k}`).toBeTruthy()
      expect(en[k], `en:${k}`).toBeTruthy()
    }
    expect(Object.keys(ko).sort()).toEqual(Object.keys(en).sort())
    expect(ko["plugin.description"]).toContain("TMDB")
    expect(en["plugin.description"]).toContain("TMDB")
    const settings = read(join(PLUGIN, "settings.json"))
    expect(settings).toContain("동의")
    expect(settings).toContain("평문")
    expect(settings).toContain("연도")
    expect(settings).toMatch(/"tmdbApiKey": "",/)
    for (const key of ["tmdbApiKey", "language", "minConfidence", "excludeTitlePatterns", "episodeTitles"]) expect(settings).toContain(`"${key}"`)
    for (const gone of ["excludeFolders", "aliases", "extraNoise"]) expect(settings, gone).not.toContain(`"${gone}"`)
    const readme = read(join(PLUGIN, "README.md"))
    for (const needle of ["평문", "백업", "그룹", "연도", "단독 영화", "plugin-data\\app.velio.tmdb\\settings.json", "shape: \"series\"", "uses TMDB and the TMDB APIs but is not endorsed, certified, or otherwise approved by TMDB."]) {
      expect(readme, needle).toContain(needle)
    }
    for (const f of ["test/corpus/tmdb-cases.json", "test/fixtures/tmdb/multi-tv.json", "test/fixtures/tmdb/multi-movie.json", "test/snapshots/tmdb-cases.json"]) {
      expect(existsSync(join(PLUGIN, f)), f).toBe(true)
    }
  })

  it("T-tmdbp-03 [Business rule] plugin-api.d.ts 사본이 examples 원본·series-mapper 사본과 같고 보강 provider·노드 범위 meta 계약을 선언한다", () => {
    const a = read(join(ROOT, "examples", "plugins", "plugin-api.d.ts"))
    expect(read(join(PLUGIN, "plugin-api.d.ts"))).toBe(a)
    expect(read(join(ROOT, "bundled-plugins", "series-mapper", "plugin-api.d.ts"))).toBe(a)
    for (const needle of ["MamEnrichmentProviderParams", "MamEnrichmentResult", "MamEnrichmentLink", "MamSeriesSeasonAttrs", "MamSeriesEpisodeAttrs", "type MamMetaScope<P>", "@deprecated"]) expect(a, needle).toContain(needle)
  })

  it("T-tmdbp-04 [Business rule] 소스 정적 점검: 이 플러그인은 asset.*·meta.status·assetId 를 쓰지 않고 excludeFolders 를 모른다", () => {
    // 설명 주석은 이 낱말들을 언급하므로 전체 줄 주석(`//`·`*`)을 뺀 코드만 본다
    const src = read(join(PLUGIN, "main.js"))
      .split("\n")
      .filter((l) => !/^\s*(\/\/|\/\*|\*)/.test(l))
      .join("\n")
    expect(src.length).toBeGreaterThan(1000)
    expect(src).not.toMatch(/['"]asset\./)
    expect(src).not.toContain("meta.status")
    expect(src).not.toMatch(/assetId\s*[,:}]/)
    expect(src).not.toContain("excludeFolders")
    expect(src).not.toContain("folderExcluded")
    expect(src).not.toContain("relPath")
  })
})

describe("tmdb — 반환 계약", () => {
  it("T-tmdbp-05 [External] 캐시 미스(unavailable)·거절(bad_request·permission_denied·not_found) → 던지지 않고 `{}`(판단 보류), en-US 재검색이 미스여도 `{}`, 설정 오류는 기본값", () => {
    for (const mode of ["unavailable", "error:bad_request", "error:permission_denied", "error:not_found"]) {
      const t = setup(fx({}), mode)
      const out = t.run(node("Harbor Lights"))
      expect(out, mode).toEqual({})
      expect("link" in out, mode).toBe(false) // `link: null`("연결 없음")과 다르다
    }
    // 한국어는 낮은 점수 히트, en-US 는 미스 → 판단을 미루고 {}(호스트가 en-US 를 받은 뒤 다시 호출)
    const retryMiss = setup(fx({ "salt road": [cand("tv", 3, "소금길", 10, "소금길")] }))
    retryMiss.state.unavailableLanguages = ["en-US"]
    expect(retryMiss.run(node("Salt Road"))).toEqual({})
    expect(retryMiss.state.searches.map((s: { language?: string }) => s.language)).toEqual([undefined, "en-US"])
    // 설정 오류: settings.get 실패, 잘못된 값 → 기본값(minConfidence 0.9, 앱 언어, 패턴 없음, 회차 정보 사용)
    const bad = setup(fx({ "harbor lights": [cand("tv", 11, "Harbor Lights")] }))
    bad.state.settingsError = "unknown_method"
    expect(bad.run(node("Harbor Lights"))).toEqual(tv(11))
    bad.state.settingsError = null
    const garbage = bad.run(node("Harbor Lights"), { language: "xx-XX", minConfidence: "high", excludeTitlePatterns: ["(", 5, "x".repeat(300)], episodeTitles: "yes" })
    expect(garbage).toEqual(tv(11))
    expect(bad.state.searches[0]).not.toHaveProperty("language")
  })

  it("T-tmdbp-06 [Business rule] 판정별 반환: 캐시 미스 `{}` · 결정된 무매치 `{link:null}` · 매치 `{link:{source,type,id,review?}}` — 모두 호스트 검증 모양", () => {
    const t = setup(fx({ "harbor lights": [cand("tv", 11, "Harbor Lights")], "dead end": [cand("tv", 5, "Zzz Qqq Www")] }))
    const hit = t.run(node("Harbor Lights"))
    const none = t.run(node("Dead End"))
    const missing = setup(fx({}), "unavailable").run(node("Harbor Lights"))
    expect(hit).toEqual(tv(11))
    expect(none).toEqual({ link: null })
    expect(missing).toEqual({})
    for (const r of [hit, none, missing, null, undefined]) expect(resultViolation(r)).toBeNull()
    expect(resultViolation({ link: { source: "tmdb", type: "tv", id: 0 } })).toBe("link id")
    expect(resultViolation({ link: null, extra: 1 })).toBe("unknown result field")
    expect(resultViolation({ link: { source: "tmdb", type: "person", id: 1 } })).toBe("link shape")
  })

  it("T-tmdbp-07 [Business rule] `seasons`: TV 연결은 생략(기본 true), 영화 연결·`episodeTitles:false` 는 false, 무매치·보류에는 없다", () => {
    const tvT = setup(fx({ memory: [cand("tv", 1, "Memory", 900)] }))
    expect(tvT.run(node("Memory"))).toEqual(tv(1))
    expect("seasons" in tvT.run(node("Memory"))).toBe(false)
    expect(tvT.run(node("Memory"), { episodeTitles: false })).toEqual({ ...tv(1), seasons: false })
    const movie = setup(fx({ memory: [cand("movie", 2, "Memory", 900)] }))
    expect(movie.run(node("Memory"))).toEqual({ link: { source: "tmdb", type: "movie", id: 2 }, seasons: false })
    const none = setup(fx({}))
    expect(none.run(node("Nothing Here"), { episodeTitles: false })).toEqual({ link: null })
    expect(setup(fx({}), "unavailable").run(node("Memory"), { episodeTitles: false })).toEqual({})
  })
})

describe("tmdb — 노드 단위 입력·호스트 호출", () => {
  it("T-tmdbp-08 [Validation] meta.search params 키는 정확히 {query, language?} — `assetId`·`type` 없음, query 는 100자 이하·경로 모양 없음, 언어 설정은 그대로 전달, 다른 호스트 메서드 호출 없음", () => {
    const t = setup(fx({}))
    const keySets = new Set<string>()
    const inputs: [ReturnType<typeof node>, Record<string, unknown>][] = [
      [node("Harbor Lights"), {}],
      [node("Harbor Lights"), { language: "ja-JP" }],
      [node("월화드라마 일밤 2부"), { language: "en-US" }],
      [node("A Very " + "Long ".repeat(40) + "Title"), {}],
      [node("Re Zero"), {}],
      [node("C:\\Videos\\Harbor"), {}],
    ]
    for (const [n, s] of inputs) {
      t.run(n, s)
      for (const p of t.state.searches as Record<string, unknown>[]) {
        keySets.add(Object.keys(p).sort().join(","))
        expect(typeof p.query).toBe("string")
        expect([...(p.query as string)].length).toBeLessThanOrEqual(100)
        expect(p.query as string).not.toMatch(/[\\/]/)
      }
    }
    expect([...keySets].sort()).toEqual(["language,query", "query"])
    t.run(node("Harbor Lights"), { language: "ja-JP" })
    expect(t.state.searches[0]).toEqual({ query: "Harbor Lights", language: "ja-JP" })
    expect(t.state.assetCalls).toBe(0)
    expect(t.state.other).toEqual([]) // asset.*·meta.status 없음
    expect(t.state.calls).toBeGreaterThan(0)
  })

  it("T-tmdbp-09 [Business rule] E7: 결과는 `node.key`·`node.title` 만의 함수 — attrs·revision·호출 순서가 달라도 같다", () => {
    const t = setup(fx({ starfall: [cand("tv", 41, "Starfall", 300), cand("movie", 42, "Starfall", 900)] }))
    const variants = [{}, { season: 1 }, { season: 2, episode: 5 }, { season: "x", extra: "y" }]
    const outs = variants.map((attrs) => JSON.stringify(t.run({ key: "starfall", title: "Starfall", attrs })))
    expect(new Set(outs).size).toBe(1)
    expect(JSON.parse(outs[0])).toEqual({ link: { source: "tmdb", type: "movie", id: 42, review: true }, seasons: false })
    // 같은 노드를 다른 인스턴스(워커 재시작)에서 처리해도 같다
    const again = setup(fx({ starfall: [cand("tv", 41, "Starfall", 300), cand("movie", 42, "Starfall", 900)] }))
    expect(JSON.stringify(again.run(node("Starfall")))).toBe(outs[0])
  })

  it("T-tmdbp-10 [Business rule] 결과에는 TMDB 제목이 없다 — 연결(source·type·id·review)만 돌려준다", () => {
    const t = setup(fx({ "harbor lights": [cand("tv", 11, "Harbor Lights", 100, "Port Tenebrae")] }))
    const out = t.run(node("Harbor Lights"))
    expect(JSON.stringify(out)).not.toContain("Port Tenebrae")
    expect(Object.keys(out.link).sort()).toEqual(["id", "source", "type"])
  })
})

describe("tmdb — 매칭 규칙 (series-mapper 3.0.0 이식)", () => {
  it("T-tmdbp-11 [Happy] 정확 일치 → 1회 검색으로 linked, 한국어 응답에 영어 제목이 없으면 en-US 재검색 후 linked(유형 1)", () => {
    // Arrange
    const t = setup(fx({ "harbor lights": [cand("tv", 11, "Harbor Lights")], "midnight orchard": [cand("tv", 22, "한밤의 과수원", 50, "한밤의 과수원")] }, { "midnight orchard": [cand("tv", 22, "Midnight Orchard", 50, "한밤의 과수원")] }))
    // Act
    const exact = t.run(node("Harbor Lights"))
    const exactCalls = t.state.searches.length
    const retried = t.run(node("Midnight Orchard"))
    // Assert
    expect(exact).toEqual(tv(11))
    expect(exactCalls).toBe(1)
    expect(retried).toEqual(tv(22))
    expect(t.state.searches.map((s: { language?: string }) => s.language)).toEqual([undefined, "en-US"])
  })

  it("T-tmdbp-12 [Business rule] 코드형·excludeTitlePatterns → `{link:null}`·검색 0, 잘못된 패턴은 무시, 제외 폴더 설정은 더 이상 효과가 없다", () => {
    const t = setup(fx({ "trip notes": [cand("tv", 5, "Trip Notes")] }))
    for (const title of ["ABP-123", "FC2-PPV-1234567", "heyzo 1234", "1pon 010120_001"]) {
      expect(t.run(node(title)), title).toEqual({ link: null })
      expect(t.state.searches, title).toHaveLength(0)
    }
    expect(t.run(node("개인 기록"), { excludeTitlePatterns: ["(", "^개인"] })).toEqual({ link: null })
    expect(t.state.searches).toHaveLength(0)
    // 3.0.0 의 excludeFolders 는 자산 신호라 없어졌다 — 설정에 있어도 같은 제목이 조회된다
    expect(t.run(node("Trip Notes"), { excludeFolders: ["personal"] })).toEqual(tv(5))
    expect(t.state.searches).toHaveLength(1)
  })

  it("T-tmdbp-13 [Boundary] 점수 0.9 → linked, 0.8·0.7 → 확인 필요, 0.6 → 연결 없음, minConfidence 설정이 경계를 옮긴다, 포함 관계는 확인 필요", () => {
    // q = abcdefghijk(11자, bigram 10개). 후보는 앞 N개 bigram 만 공유해 Dice = N/10
    const titles: Record<string, string> = { s90: "abcdefghijz", s80: "abcdefghizz", s70: "abcdefghzzz", s60: "abcdefgzzzz" }
    const link = (title: string, settings: Record<string, unknown> = {}) => setup(fx({ abcdefghijk: [cand("movie", 1, title)] })).run(node("abcdefghijk"), settings).link
    const m = (extra: Record<string, unknown> = {}) => ({ source: "tmdb", type: "movie", id: 1, ...extra })
    expect(link(titles.s90)).toEqual(m())
    expect(link(titles.s80)).toEqual(m({ review: true }))
    expect(link(titles.s70)).toEqual(m({ review: true }))
    expect(link(titles.s60)).toBeNull()
    expect(link(titles.s80, { minConfidence: 0.8 })).toEqual(m())
    expect(link(titles.s70, { minConfidence: 0.8 })).toEqual(m({ review: true }))
    // 0.6 은 바닥(포함) — minConfidence 를 0.6 이하로 낮추면 연결, 0.6 미만(0.5)은 설정과 무관하게 연결하지 않는다
    expect(link(titles.s60, { minConfidence: 0 })).toEqual(m())
    expect(link("abcdefzzzzz", { minConfidence: 0 })).toBeNull()
    // 포함 관계: 질의가 후보 제목 안에 있으면 0.7~0.8 → 확인 필요
    const contained = setup(fx({ starfall: [cand("movie", 7, "Starfall Rising Tide Saga")] }))
    expect(contained.run(node("Starfall")).link).toEqual({ source: "tmdb", type: "movie", id: 7, review: true })
  })

  it("T-tmdbp-14 [Business rule] 동명(0.9 이상 둘 이상, TV·영화 섞어서) → 투표 수 최대 + review, 하나뿐이면 linked, 투표 동률은 결정적, 부가 영상 접미는 항상 확인 필요", () => {
    const same = setup(fx({ memory: [cand("tv", 1, "Memory", 120), cand("movie", 2, "Memory", 900), cand("movie", 3, "Memory Lane", 5000)] }))
    expect(same.run(node("Memory")).link).toEqual({ source: "tmdb", type: "movie", id: 2, review: true })
    const single = setup(fx({ memory: [cand("tv", 1, "Memory", 120), cand("movie", 3, "Memory Lane", 5000)] }))
    expect(single.run(node("Memory"))).toEqual(tv(1))
    const tie = setup(fx({ crash: [cand("movie", 9, "Crash", 10), cand("tv", 9, "Crash", 10), cand("tv", 4, "Crash", 10)] }))
    expect(tie.run(node("Crash")).link).toEqual({ source: "tmdb", type: "tv", id: 4, review: true })
    // 부가 영상 접미 → 부모 작품으로 검색, 항상 확인 필요
    const extra = setup(fx({ "달빛 정원": [cand("tv", 8, "달빛 정원")] }))
    expect(extra.run(node("달빛 정원 비하인드"))).toEqual(tv(8, { review: true }))
    expect(extra.state.searches[0].query).toBe("달빛 정원")
  })

  it("T-tmdbp-15 [Business rule] 동명(현지화 제목 동일): 원제가 달라 점수는 1건만 0.9 이상이어도 같은 현지화 제목 후보가 있으면 투표 수 최대 + review, 제목이 다르면 단독 linked, en-US 재검색 뒤에도 동일", () => {
    // Arrange — 2026-12-06 실응답(/search/multi ko-KR "Cowboy Bebop") 축약
    const bebop = [
      cand("tv", 84469, "카우보이 비밥", 506, "Cowboy Bebop"),
      cand("movie", 525191, "COWBOY BEBOP PV 2021", 3, "COWBOY BEBOP PV 2021"),
      cand("tv", 30991, "카우보이 비밥", 2089, "カウボーイビバップ"),
      cand("movie", 11299, "카우보이 비밥: 천국의 문", 1200, "カウボーイビバップ 天国の扉"),
    ]
    const same = setup(fx({ "cowboy bebop": bebop }))
    // Act / Assert
    expect(same.run(node("Cowboy Bebop"))).toEqual(tv(30991, { review: true }))
    expect(same.state.searches).toHaveLength(1)
    // 음성 — 현지화 제목이 서로 다르면(영화 부제 포함) 동명이 아니다: 1건만 0.9 이상 → review 없이 linked
    const distinct = setup(fx({ "cowboy bebop": [bebop[0], bebop[1], bebop[3]] }))
    expect(distinct.run(node("Cowboy Bebop"))).toEqual(tv(84469))
    // en-US 재검색 경로 — ko 응답은 저점수, en 응답의 제목이 같은 두 후보 → 투표 수 최대 + review
    const retry = setup(fx({ "salt road": [cand("tv", 3, "소금길", 10, "소금길")] }, { "salt road": [cand("tv", 3, "Salt Road", 10, "소금길"), cand("tv", 4, "Salt Road", 700, "염로")] }))
    expect(retry.run(node("Salt Road"))).toEqual(tv(4, { review: true }))
    expect(retry.state.searches.map((s: { language?: string }) => s.language)).toEqual([undefined, "en-US"])
  })

  it("T-tmdbp-16 [Validation] ID 태그 key `tmdb:1399` → 검색 0, TV 1399 직접 연결, imdb·tvdb key 는 검색으로, 범위 밖 id 는 검색으로, 제목 제외가 태그보다 먼저", () => {
    const t = setup(fx({ "harbor lights": [cand("tv", 11, "Harbor Lights")] }))
    expect(t.run({ key: "tmdb:1399", title: "Harbor Lights" })).toEqual(tv(1399))
    expect(t.state.searches).toHaveLength(0)
    expect(t.run({ key: "imdb:tt1234567", title: "Harbor Lights" })).toEqual(tv(11))
    expect(t.state.searches).toHaveLength(1)
    expect(t.run({ key: "tvdb:81189", title: "Harbor Lights" })).toEqual(tv(11))
    // 범위 밖·형식 밖 id 는 직접 연결하지 않고 검색으로 넘긴다
    for (const key of ["tmdb:99999999999", "tmdb:0", "tmdb:2147483648", "tmdb:12a"]) {
      const out = t.run({ key, title: "Harbor Lights" })
      expect(out.link?.id, key).toBe(11)
    }
    // 제목 제외가 ID 태그보다 먼저(3.0.0 과 같은 순서)
    expect(t.run({ key: "tmdb:5", title: "ABP-123" })).toEqual({ link: null })
    expect(t.state.searches).toHaveLength(0)
  })

  it("T-tmdbp-17 [Business rule] 구성 플러그인(series-mapper)이 `[tmdbid-N]` 이름에서 노드 key `tmdb:N` 을 만들고, 이 플러그인이 그 key 에서 TV N 으로 직접 연결한다(영화 파일은 key 가 제목이라 검색)", () => {
    const sm = loadSeries()
    const parse = (fileName: string) => {
      sm.state.current = { fileName, relPath: fileName, sizeBytes: 1610612736, siblings: [{ fileName, sizeBytes: 1610612736, mediaType: "video" }] }
      return sm.handlers.series({ assetId: 1, kind: "structure", revision: 1 })
    }
    const t = setup(fx({ "harbor lights": [cand("tv", 11, "Harbor Lights")] }))
    const episode = parse("Harbor.Lights.S01E01 [tmdbid-1399].mkv")
    expect(episode.path[0].key).toBe("tmdb:1399")
    expect(t.run(episode.path[0])).toEqual(tv(1399))
    expect(t.state.searches).toHaveLength(0)
    const movie = parse("Harbor Lights (2020) [tmdbid-555].mkv")
    expect(movie.path[0].key).not.toMatch(/^tmdb:/)
    expect(t.run(movie.path[0]).link?.id).toBe(11)
    expect(t.state.searches).toHaveLength(1)
  })

  it("T-tmdbp-18 [Business rule] 단독 영화 노드: 영화 후보면 type movie + `seasons:false`, 코드형 단독 영화는 `{link:null}`·검색 0", () => {
    const t = setup(fx({ "the last lantern": [cand("movie", 77, "The Last Lantern", 400)] }))
    expect(t.run(node("The Last Lantern"))).toEqual({ link: { source: "tmdb", type: "movie", id: 77 }, seasons: false })
    expect(t.state.searches).toHaveLength(1)
    expect(t.run(node("SSNI-456"))).toEqual({ link: null })
    expect(t.state.searches).toHaveLength(0)
  })

  it("T-tmdbp-19 [Validation] 방어: person·type 없음·알 수 없는 type·잘못된 id 후보는 점수에 들어가지 않는다(인물 id 저장 금지)", () => {
    const person = { id: 900001, type: "person", title: "Harbor Lights", originalTitle: "Harbor Lights", voteCount: 99999, popularity: 99 }
    const bad = [person, { id: 5, title: "Harbor Lights" }, { id: 6, type: "collection", title: "Harbor Lights" }, cand("tv", 0, "Harbor Lights"), cand("tv", 1.5, "Harbor Lights"), cand("tv", 2147483648, "Harbor Lights"), null, "x"]
    const withGood = setup(fx({ "harbor lights": [...bad, cand("movie", 12, "Harbor Lights", 10)] }))
    expect(withGood.run(node("Harbor Lights")).link).toEqual({ source: "tmdb", type: "movie", id: 12 })
    const onlyBad = setup(fx({ "harbor lights": bad }))
    const out = onlyBad.run(node("Harbor Lights"))
    expect(out).toEqual({ link: null })
    expect(JSON.stringify(out)).not.toContain("900001")
  })
})

describe("tmdb — 합성 코퍼스·시리즈 코퍼스 연쇄", () => {
  it("T-tmdbp-20 [Business rule] 합성 코퍼스: TV high ≥ 85%, 자동 연결 오연결 ≤ 1/40, 기대 100% 일치(link·seasons·검색 수), 스냅샷·계약 위반 없음, 제외 사례 검색 0 (실데이터 수치 아님)", () => {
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

  it("T-tmdbp-21 [Business rule] series-mapper 코퍼스 전체의 1단 노드 → 보강 핸들러: 계약 위반 0, 같은 key·제목은 결과가 하나, `assetId` 호출 0, 호스트 호출이 예산 이내", () => {
    const r = runCorpusChain()
    expect(r.cases).toBeGreaterThanOrEqual(150)
    expect(r.problems).toEqual([])
    expect(r.inconsistent).toEqual([])
    expect(r.assetCalls).toBe(0)
    expect(r.linked).toBeGreaterThan(0)
    expect(r.maxCalls).toBeLessThanOrEqual(MAX_HOST_CALLS)
  })

  it("T-tmdbp-22 [Business rule] 히트 메모: 같은 질의는 한 번만 묻고, stale 응답은 기억하지 않으며, 설정이 바뀌면 비운다", () => {
    const total = loadPlugin("fixture", fx({ "harbor lights": [cand("tv", 11, "Harbor Lights")] }))
    total.run(node("Harbor Lights"))
    total.run(node("Harbor Lights"))
    expect(total.state.searches).toHaveLength(1)
    total.state.settings = { minConfidence: 0.5 }
    total.run(node("Harbor Lights"))
    expect(total.state.searches).toHaveLength(2)
    const stale = loadPlugin("fixture", fx({ "harbor lights": [cand("tv", 11, "Harbor Lights")] }))
    stale.state.stale = true
    stale.run(node("Harbor Lights"))
    stale.run(node("Harbor Lights"))
    expect(stale.state.searches).toHaveLength(2)
  })
})
