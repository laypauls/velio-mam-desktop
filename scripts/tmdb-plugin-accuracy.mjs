// TMDB 보강 플러그인(`bundled-plugins/tmdb`) 정확도·계약 리포트 — 개발용 빠른 반복 도구. **합성 TMDB 응답만 쓰고 실호출은 0건이다.**
// (3.0.0 시절 `tmdb-mapper-accuracy.mjs` 의 후속 — 대상이 series-mapper 안 TMDB 코드에서 이 보강 플러그인의 노드 단위 핸들러로 바뀌었다)
//
// 주의: Node(V8) `node:vm` 에서 main.js 를 돌린다. 실제 플러그인은 QuickJS-NG 워커에서 돌아가므로 정규식·유니코드 동작이 미세하게 다를 수 있다.
// 합성 응답(test/fixtures/tmdb, `person` 섞임)에서 나온 수치는 **회귀 지표일 뿐 실제 TMDB 정확도가 아니다**(실데이터 PoC 는 저장소 밖 스크립트).
// NOTE: V8 dev harness with SYNTHETIC multi responses — a regression gauge, not real TMDB accuracy. Zero real HTTP.
//
// 사용: node scripts/tmdb-plugin-accuracy.mjs [--update]
//   --update   bundled-plugins/tmdb/test/snapshots/tmdb-cases.json 을 현재 결과로 다시 쓴다 (없으면 작성)
// 실행 내용:
//   1) 합성 코퍼스(test/corpus/tmdb-cases.json) — 사례마다 새 플러그인 인스턴스, 노드 하나 입력, 기대 `link`·호출 수 비교, TV high 비율·오연결 비율
//   2) series-mapper 코퍼스 전체 → 1단 노드(key·title) → 보강 핸들러(오라클 응답) — 같은 key 의 결과가 하나뿐인지(E7), 호스트 호출 예산, `assetId` 가 한 번도 안 가는지
// 종료 코드: 목표 미달·불일치·스냅샷 변경·계약 위반 중 하나라도 있으면 1.

import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs"
import { dirname, join, resolve } from "node:path"
import { fileURLToPath, pathToFileURL } from "node:url"
import vm from "node:vm"
import { loadPlugin as loadSeries } from "./series-mapper-accuracy.mjs"

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..")
export const TMDB_DIR = join(ROOT, "bundled-plugins", "tmdb")
const TMDB_TEST = join(TMDB_DIR, "test")
export const SERIES_DIR = join(ROOT, "bundled-plugins", "series-mapper")

/** 합성 코퍼스 목표 — 계획 단계 3 완료 기준의 회귀 판(제외 후 TV high ≥ 85%, 자동 연결 오연결 ≤ 1/40). 실데이터 수치가 아니다 */
export const TARGETS = { tvHigh: 0.85, mislinkRate: 1 / 40, exact: 1 }
export const MIN_CASES = 60
/** settings.get + meta.search(ko-KR, en-US) — 자산·`meta.status` 호출이 없다 */
export const MAX_HOST_CALLS = 3
const LANGS = ["ko-KR", "en-US", "ja-JP", "de-DE", "es-ES", "fr-FR"]

const readJson = (p) => JSON.parse(readFileSync(p, "utf8").replace(/\r\n/g, "\n"))
const hostErr = (code, message) => Object.assign(new Error(message ?? code), { code })

/** 호스트의 질의 정규화(NFKC·소문자·공백 1칸)와 같은 키 */
export const queryKey = (q) => q.normalize("NFKC").toLowerCase().split(/\s+/).filter(Boolean).join(" ")
/** 오라클 id: 정규화한 질의의 해시(같은 제목 = 같은 id) */
const oracleId = (q) => {
  let h = 7
  for (const ch of q.normalize("NFKC").toLowerCase().replace(/[^\p{L}\p{N}]+/gu, "")) h = (h * 31 + ch.codePointAt(0)) % 2000000000
  return h + 1
}

/** 합성 응답표: { "ko-KR": { <질의 키>: 후보[] }, "en-US": {…} } — fixtures/tmdb/*.json 병합 */
export function loadFixtures() {
  const dir = join(TMDB_TEST, "fixtures", "tmdb")
  const out = Object.fromEntries(LANGS.map((l) => [l, {}]))
  for (const f of readdirSync(dir).filter((x) => x.endsWith(".json")).sort()) {
    for (const [lang, table] of Object.entries(readJson(join(dir, f)).responses)) {
      for (const [q, list] of Object.entries(table)) out[lang][q] = [...(out[lang][q] ?? []), ...list]
    }
  }
  return out
}

/**
 * 플러그인을 stub `mam` 과 함께 로드한다. mode: "fixture"(합성 응답표) · "oracle"(질의마다 정확 일치 1건) · "unavailable" · "none"(unknown_method) · "error:<code>".
 * 노드 범위 호스트를 흉내 낸다: `meta.search` params 는 `{query, language?}` 만 허용하고 `assetId` 가 있으면 `bad_request`(실제 호스트와 같음, `state.assetCalls` 에 센다),
 * `asset.*`·`meta.status` 등 그 밖의 메서드는 `state.other` 에 기록하고 던진다. 시험은 state.settings·settingsError·stale·unavailableLanguages 를 바꿔 가며 run(node) 한다.
 * @returns {{ run: (node: { key: string, title: string, attrs?: object }) => any, state: any, handlers: any }}
 */
export function loadPlugin(mode, fixtures) {
  const handlers = {}
  const state = { settings: {}, settingsError: null, stale: false, unavailableLanguages: [], searches: [], calls: 0, assetCalls: 0, other: [] }
  const mam = {
    providers: { register: (id, fn) => void (handlers[id] = fn) },
    commands: { register() {} },
    log: { debug() {}, info() {}, warn() {}, error() {} },
    host: {
      call(method, params) {
        state.calls++
        if (method === "settings.get") {
          if (state.settingsError) throw hostErr(state.settingsError)
          const revision = `r${[...JSON.stringify(state.settings)].reduce((h, c) => (h * 31 + c.charCodeAt(0)) % 1000000007, 7).toString(16)}`
          return params?.ifRevision === revision ? { unchanged: true, revision } : { values: structuredClone(state.settings), revision }
        }
        if (method === "meta.search") {
          state.searches.push(params)
          if ("assetId" in params) {
            state.assetCalls++
            throw hostErr("bad_request", "assetId is not allowed in node scope")
          }
          const keys = Object.keys(params).sort().join(",")
          if (!["query", "language,query"].includes(keys)) throw hostErr("bad_request", "invalid params")
          if (params.language !== undefined && !LANGS.includes(params.language)) throw hostErr("bad_request", "invalid language")
          if (mode === "none") throw hostErr("unknown_method")
          if (mode.startsWith("error:")) throw hostErr(mode.slice(6))
          if (mode === "unavailable") throw hostErr("unavailable", "not cached")
          const language = params.language ?? "ko-KR"
          if (state.unavailableLanguages.includes(language)) throw hostErr("unavailable", "not cached")
          if (mode === "oracle") {
            const id = oracleId(params.query)
            return { status: "hit", stale: false, language, results: [{ id, type: "tv", title: params.query, originalTitle: params.query, originalLanguage: "ko", year: null, originCountry: [], voteCount: 1, popularity: 1 }] }
          }
          return { status: "hit", stale: state.stale, language, results: structuredClone(fixtures[language]?.[queryKey(params.query)] ?? []) }
        }
        state.other.push(method)
        throw hostErr(method.startsWith("asset.") ? "not_found" : "unknown_method")
      },
    },
  }
  vm.runInNewContext(readFileSync(join(TMDB_DIR, "main.js"), "utf8"), { mam }, { filename: "main.js" })
  const run = (node) => handlers.tmdb({ kind: "enrichment", shape: "series", node: { key: node.key, title: node.title, depth: 1, attrs: node.attrs ?? {} }, revision: 1 }) ?? null
  return { run, state, handlers }
}

/** 반환값이 호스트 검증을 통과할 모양인가(`{}` | `{link:null}` | `{link:{source,type,id,review?}, seasons?:false}`) — 어긋나면 사유 */
export function resultViolation(res) {
  if (res === null || res === undefined) return null
  if (typeof res !== "object" || Array.isArray(res)) return "result type"
  if (Object.keys(res).some((k) => k !== "link" && k !== "seasons")) return "unknown result field"
  if (res.seasons !== undefined && typeof res.seasons !== "boolean") return "seasons type"
  if (res.seasons !== undefined && res.link === undefined) return "seasons without link"
  const l = res.link
  if (l === undefined || l === null) return null
  const keys = Object.keys(l).sort().join(",")
  if (!["id,source,type", "id,review,source,type"].includes(keys) || l.source !== "tmdb" || !["tv", "movie"].includes(l.type)) return "link shape"
  if (!Number.isInteger(l.id) || l.id < 1 || l.id > 2147483647) return "link id"
  if (l.review !== undefined && l.review !== true) return "link review"
  return null
}

const sameJson = (a, b) => JSON.stringify(a) === JSON.stringify(b)
/** 코퍼스 기대 `link`({type,id,review?} | null) → 플러그인 출력 형태 */
const expectedLink = (e) => (e === null ? null : { source: "tmdb", type: e.type, id: e.id, ...(e.review ? { review: true } : {}) })
/** 기대 `seasons`: 설정 `episodeTitles:false` 이거나 영화 연결이면 false(규칙에서 직접 계산 — 구현을 보지 않는다), 아니면 생략 */
const expectedSeasons = (e, settings) => (e !== null && (e.type === "movie" || settings.episodeTitles === false) ? false : undefined)

/** 합성 코퍼스 실행 */
export function runTmdbCases({ update = false } = {}) {
  const fixtures = loadFixtures()
  const group = readJson(join(TMDB_TEST, "corpus", "tmdb-cases.json"))
  const failures = []
  const problems = []
  const snap = {}
  const m = { exact: { ok: 0, total: 0 }, scored: 0, auto: 0, autoRight: 0, review: 0, none: 0, omit: 0, searchTotal: 0, noCallOk: 0, noCallTotal: 0, persons: 0 }
  const ids = new Set()
  for (const c of group.cases) {
    if (ids.has(c.id)) problems.push(`duplicate id ${c.id}`)
    ids.add(c.id)
    const { run, state } = loadPlugin("fixture", fixtures)
    state.settings = c.settings ?? {}
    let out
    try {
      out = run(c.input.node)
    } catch (e) {
      problems.push(`${c.id} threw ${e && e.message}`)
      out = null
    }
    if (state.calls > MAX_HOST_CALLS) problems.push(`${c.id} ${state.calls} host calls (> ${MAX_HOST_CALLS})`)
    if (state.assetCalls > 0) problems.push(`${c.id} meta.search passed assetId`)
    if (state.other.length > 0) problems.push(`${c.id} unexpected host methods ${state.other.join(",")}`)
    const v = resultViolation(out)
    if (v) problems.push(`${c.id} output contract: ${v}`)
    const got = out ? { link: out.link === undefined ? "omit" : out.link, seasons: out.seasons ?? null, searches: state.searches.length } : null
    snap[c.id] = got

    const e = c.expected
    const diff = []
    if (!out) diff.push("null result")
    else {
      const linkGot = got.link === "omit" ? undefined : got.link
      if (!sameJson(linkGot, expectedLink(e.link))) diff.push(`link ${JSON.stringify(got.link)} != ${JSON.stringify(e.link)}`)
      const seasonsExpected = expectedSeasons(e.link, c.settings ?? {})
      if (!sameJson(out.seasons, seasonsExpected)) diff.push(`seasons ${JSON.stringify(out.seasons)} != ${JSON.stringify(seasonsExpected)}`)
      if (e.searchCalls !== undefined && got.searches !== e.searchCalls) diff.push(`search calls ${got.searches} != ${e.searchCalls}`)
      if (e.searchCalls === 0) {
        m.noCallTotal++
        if (got.searches === 0) m.noCallOk++
      }
    }
    m.exact.total++
    if (diff.length === 0) m.exact.ok++
    else failures.push(`${c.id}  ${c.input.node.key} / ${c.input.node.title}\n      ${diff.join("\n      ")}`)

    // TV high 비율: 검색으로 판단한 TV 사례만(제외·ID 태그 제외)
    const searched = e.searchCalls !== 0
    if (c.kind === "tv" && searched && out) {
      m.scored++
      const r = got.link
      if (r === "omit") m.omit++
      else if (r === null) m.none++
      else if (r.review) m.review++
      else {
        m.auto++
        if (e.link && !e.link.review && e.link.id === r.id && e.link.type === r.type) m.autoRight++
      }
    }
    m.searchTotal += got ? got.searches : 0
  }
  m.persons = Object.values(fixtures).reduce((n, t) => n + Object.values(t).flat().filter((x) => x.type === "person").length, 0)

  const snapshotDiffs = []
  const snapPath = join(TMDB_TEST, "snapshots", "tmdb-cases.json")
  if (update || !existsSync(snapPath)) {
    mkdirSync(dirname(snapPath), { recursive: true })
    const lines = Object.entries(snap).map(([id, v]) => ` ${JSON.stringify(id)}: ${JSON.stringify(v)}`)
    writeFileSync(snapPath, `{\n${lines.join(",\n")}\n}\n`)
  } else {
    const old = readJson(snapPath)
    for (const id of new Set([...Object.keys(old), ...Object.keys(snap)])) if (sameJson(old[id], snap[id]) === false) snapshotDiffs.push(id)
  }
  if (group.cases.length < MIN_CASES) problems.push(`corpus has ${group.cases.length} cases (< ${MIN_CASES})`)
  return { metrics: m, cases: group.cases.length, failures, problems, snapshotDiffs }
}

/**
 * series-mapper 코퍼스 전체 → 1단 노드(key·title) → 보강 핸들러(오라클 응답: 질의마다 정확 일치 1건).
 * 같은 1단 key 의 결과가 하나뿐인지(E7), 호스트 호출 수가 예산 이내인지, `meta.search` 에 `assetId` 가 간 적이 없는지 본다.
 * 하나의 플러그인 인스턴스로 전체를 돌려 워커 수명처럼 메모가 쌓이게 한다. 노드는 `attrs` 를 포함해 호스트처럼 `{ season }` 이 아닌 빈 객체를 준다(1단 노드).
 */
export function runCorpusChain() {
  const dir = join(SERIES_DIR, "test", "corpus")
  const files = readdirSync(dir).filter((f) => f.endsWith(".json")).sort()
  const tm = loadPlugin("oracle")
  const sm = loadSeries()
  const res = { cases: 0, nodes: 0, problems: [], keyResults: new Map(), linked: 0, nulls: 0, omitted: 0, maxCalls: 0, assetCalls: 0 }
  for (const f of files) {
    for (const c of readJson(join(dir, f)).cases) {
      res.cases++
      sm.state.current = c.input
      let s
      try {
        s = sm.handlers.series({ assetId: 1, kind: "structure", revision: 1 }) ?? null
      } catch (e) {
        res.problems.push(`${c.id} series-mapper threw ${e && e.message}`)
        continue
      }
      if (!s) continue
      const node = s.path[0]
      res.nodes++
      tm.state.calls = 0
      tm.state.searches = []
      let out
      try {
        out = tm.run({ key: node.key, title: node.title })
      } catch (e) {
        res.problems.push(`${c.id} threw ${e && e.message}`)
        continue
      }
      res.maxCalls = Math.max(res.maxCalls, tm.state.calls)
      if (tm.state.calls > MAX_HOST_CALLS) res.problems.push(`${c.id} ${tm.state.calls} host calls (> ${MAX_HOST_CALLS})`)
      const v = resultViolation(out)
      if (v) res.problems.push(`${c.id} output contract: ${v}`)
      if (out.link === undefined) res.omitted++
      else if (out.link === null) res.nulls++
      else res.linked++
      // 같은 1단 key 인 노드는 제목 표기가 달라도 결과가 같아야 한다(E7) — (key, title) 이 같은 호출은 한 번만 센다
      const set = res.keyResults.get(node.key) ?? new Set()
      set.add(`${node.title}=>${JSON.stringify(out)}`)
      res.keyResults.set(node.key, set)
    }
  }
  res.assetCalls = tm.state.assetCalls
  if (tm.state.other.length > 0) res.problems.push(`unexpected host methods ${[...new Set(tm.state.other)].join(",")}`)
  // 제목이 같은데 결과가 다른 경우만 불일치(제목 표기가 다른 같은 key 는 질의가 달라 결과가 다를 수 있는 알려진 한계 — 별도 집계)
  res.inconsistent = []
  res.titleVariants = []
  for (const [k, set] of res.keyResults) {
    const byTitle = new Map()
    for (const x of set) {
      const [t, r] = x.split("=>")
      byTitle.set(t, new Set([...(byTitle.get(t) ?? []), r]))
    }
    if ([...byTitle.values()].some((s) => s.size > 1)) res.inconsistent.push(k)
    if (new Set([...set].map((x) => x.split("=>")[1])).size > 1) res.titleVariants.push(k)
  }
  return res
}

function main() {
  const update = process.argv.includes("--update")
  const r = runTmdbCases({ update })
  const p = runCorpusChain()
  const m = r.metrics
  const pct = (a, b) => (b === 0 ? "n/a" : `${((a / b) * 100).toFixed(1)}%`)
  console.log(`tmdb plugin accuracy — dev V8 harness (node:vm), SYNTHETIC multi responses (incl. ${m.persons} person items), zero real HTTP. NOT real TMDB accuracy.`)
  console.log(`\n[1] synthetic cases: ${r.cases}`)
  const high = m.scored === 0 ? 0 : m.auto / m.scored
  const mis = m.auto === 0 ? 0 : (m.auto - m.autoRight) / m.auto
  const rows = [
    ["TV auto-linked (high) / searched TV", `${pct(m.auto, m.scored)}  (${m.auto}/${m.scored})`, `target >= ${TARGETS.tvHigh * 100}%`, high < TARGETS.tvHigh],
    ["Auto-link wrong (mislink) / auto-linked", `${pct(m.auto - m.autoRight, m.auto)}  (${m.auto - m.autoRight}/${m.auto})`, `target <= 1/40`, mis > TARGETS.mislinkRate],
    ["Exact expectation match", `${pct(m.exact.ok, m.exact.total)}  (${m.exact.ok}/${m.exact.total})`, "target 100%", m.exact.ok / m.exact.total < TARGETS.exact],
  ]
  let fail = false
  for (const [label, val, tgt, bad] of rows) {
    if (bad) fail = true
    console.log(`  ${label.padEnd(42)} ${val.padEnd(18)} ${tgt}${bad ? "  << BELOW" : ""}`)
  }
  console.log(`  TV review ${m.review} · no link ${m.none} · omitted ${m.omit} · meta.search calls ${m.searchTotal} · exclusions with 0 calls ${m.noCallOk}/${m.noCallTotal}`)
  console.log(`\n[2] series-mapper corpus -> tmdb handler (oracle host: one exact candidate per query): ${p.cases} cases, ${p.nodes} nodes`)
  console.log(`  linked ${p.linked} · link null ${p.nulls} · omitted ${p.omitted} · max host calls ${p.maxCalls} (budget ${MAX_HOST_CALLS}) · assetId calls ${p.assetCalls}`)
  console.log(`  same depth-1 key + same title with different result (E7): ${p.inconsistent.length} · same key with title variants giving different results (known limit): ${p.titleVariants.length}`)
  if (p.inconsistent.length || p.assetCalls) fail = true
  if (r.failures.length) {
    fail = true
    console.log(`\nMismatches (${r.failures.length}):`)
    for (const x of r.failures) console.log(`  ${x}`)
  }
  if (p.inconsistent.length) console.log(`\nE7 key inconsistencies (${p.inconsistent.length}): ${p.inconsistent.slice(0, 30).join(", ")}`)
  const problems = [...r.problems, ...p.problems]
  if (problems.length) {
    fail = true
    console.log(`\nProblems (${problems.length}):`)
    for (const x of problems) console.log(`  ${x}`)
  }
  if (r.snapshotDiffs.length) {
    fail = true
    console.log(`\nSnapshot changed for ${r.snapshotDiffs.length} case(s) — review, then re-run with --update:`)
    for (const x of r.snapshotDiffs.slice(0, 50)) console.log(`  ${x}`)
  }
  if (update) console.log("\nSnapshot written.")
  process.exit(fail ? 1 : 0)
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) main()
