// TMDB 연결 정확도·계약 리포트 (3.0.0~ series-mapper 대상; 파일 이름은 tmdb-mapper 시절 그대로) — 개발용 빠른 반복 도구. **합성 TMDB 응답만 쓰고 실호출은 0건이다.**
//
// 주의: Node(V8) `node:vm` 에서 main.js 를 돌린다. 실제 플러그인은 QuickJS-NG 워커에서 돌아가므로 정규식·유니코드 동작이 미세하게 다를 수 있다.
// 합성 응답(test/fixtures/tmdb, `person` 섞임)에서 나온 수치는 **회귀 지표일 뿐 실제 TMDB 정확도가 아니다**(실데이터 PoC 는 저장소 밖 스크립트).
// NOTE: V8 dev harness with SYNTHETIC multi responses — a regression gauge, not real TMDB accuracy. Zero real HTTP.
//
// 사용: node scripts/tmdb-mapper-accuracy.mjs [--update] [--verbose]
//   --update   test/snapshots/tmdb-cases.json 을 현재 결과로 다시 쓴다 (없으면 작성)
// 실행 내용:
//   1) 합성 코퍼스(test/corpus/tmdb-cases.json) — 사례마다 새 플러그인 인스턴스, 기대 `ref`·호출 수 비교, TV high 비율·오연결 비율
//   2) series-mapper 코퍼스 전체 — tmdb-mapper 경로가 series-mapper 2.0.0 과 같은지(T-tmdbmap-16), 같은 key 의 `ref` 일관성(E7), 호스트 호출 예산
// 종료 코드: 목표 미달·불일치·스냅샷 변경·계약 위반 중 하나라도 있으면 1.

import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs"
import { dirname, join, resolve } from "node:path"
import { fileURLToPath, pathToFileURL } from "node:url"
import vm from "node:vm"
import { contractViolation } from "./series-mapper-accuracy.mjs"

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..")
export const TMDB_DIR = join(ROOT, "bundled-plugins", "series-mapper") // 3.0.0~ TMDB 연결은 series-mapper 가 한다(tmdb-mapper 은퇴)
const TMDB_TEST = join(TMDB_DIR, "test", "tmdb")
export const SERIES_DIR = join(ROOT, "bundled-plugins", "series-mapper")

/** 합성 코퍼스 목표 — 계획 단계 3 완료 기준의 회귀 판(제외 후 TV high ≥ 85%, 자동 연결 오연결 ≤ 1/40). 실데이터 수치가 아니다 */
export const TARGETS = { tvHigh: 0.85, mislinkRate: 1 / 40, exact: 1 }
export const MIN_CASES = 60
/** settings.get + asset.get + asset.siblings + meta.status + meta.search(ko-KR, en-US) */
export const MAX_HOST_CALLS = 6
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
 * state.status: "granted"(기본, mode "none" 은 "none") · "denied"(granted:false) · "none"(unknown_method) · "error:<code>" — `meta.status` 응답. 시험은 state.input·settings·settingsError·stale 을 바꿔 가며 run() 한다.
 * @returns {{ run: (assetId?: number) => any, state: { input: any, settings: any, searches: any[], calls: number } }}
 */
export function loadPlugin(dir, mode, fixtures) {
  const handlers = {}
  const state = { input: null, settings: {}, settingsError: null, status: mode === "none" ? "none" : "granted", statusCalls: 0, stale: false, unavailableLanguages: [], searches: [], calls: 0 }
  const mam = {
    providers: { register: (id, fn) => void (handlers[id] = fn) },
    commands: { register() {} },
    log: { debug() {}, info() {}, warn() {}, error() {} },
    host: {
      call(method, params) {
        state.calls++
        const inp = state.input
        if (method === "settings.get") {
          if (state.settingsError) throw hostErr(state.settingsError)
          const revision = `r${[...JSON.stringify(state.settings)].reduce((h, c) => (h * 31 + c.charCodeAt(0)) % 1000000007, 7).toString(16)}`
          return params?.ifRevision === revision ? { unchanged: true, revision } : { values: structuredClone(state.settings), revision }
        }
        if (method === "asset.get") {
          const info = { assetId: params.assetId, mediaType: "video", status: "active", availability: "online", presence: "present", fileName: inp.fileName, sizeBytes: inp.sizeBytes ?? null }
          if (inp.relPath !== undefined) info.relPath = inp.relPath
          return info
        }
        if (method === "asset.siblings") {
          if (inp.siblingsError) throw hostErr(inp.siblingsError)
          return { items: (inp.siblings ?? []).map((s, i) => ({ assetId: 1000 + i, fileName: s.fileName, sizeBytes: s.sizeBytes ?? null, mediaType: s.mediaType ?? "video" })), truncated: !!inp.truncated }
        }
        if (method === "meta.status") {
          state.statusCalls++
          if (Object.keys(params ?? {}).length > 0) throw hostErr("bad_request", "params must be empty")
          if (state.status === "none") throw hostErr("unknown_method")
          if (state.status.startsWith("error:")) throw hostErr(state.status.slice(6))
          return { granted: state.status === "granted" }
        }
        if (method === "meta.search") {
          state.searches.push(params)
          const keys = Object.keys(params).sort().join(",")
          if (!["assetId,query", "assetId,language,query"].includes(keys)) throw hostErr("bad_request", "invalid params")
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
        throw hostErr("unknown_method")
      },
    },
  }
  vm.runInNewContext(readFileSync(join(dir, "main.js"), "utf8"), { mam }, { filename: "main.js" })
  return { run: (assetId = 1) => handlers.series({ assetId, kind: "structure", revision: 1 }) ?? null, state }
}

/** `ref` 필드가 호스트 검증을 통과할 모양인가 — 어긋나면 사유 */
export function refViolation(out) {
  if (out === null) return null
  const big = (n) => Number.isInteger(n) && n >= 1 && n <= 2147483647
  const r0 = out.path[0]?.ref
  if (r0 !== undefined && r0 !== null) {
    const keys = Object.keys(r0).sort().join(",")
    if (!["id,source,type", "id,review,source,type"].includes(keys) || r0.source !== "tmdb" || !["tv", "movie"].includes(r0.type) || !big(r0.id)) return "path[0].ref shape"
    if (r0.review !== undefined && r0.review !== true) return "path[0].ref review"
  }
  const r1 = out.path[1]?.ref
  if (r1 !== undefined) {
    if (out.path.length < 2 || r1 === null || Object.keys(r1).sort().join(",") !== "season,source" || r1.source !== "tmdb" || !(r1.season >= 0 && r1.season <= 1000)) return "path[1].ref shape"
    if (r0 && r0.type === "movie") return "path[1].ref with movie"
  }
  for (const n of out.path.slice(2)) if (n.ref !== undefined) return "ref beyond depth 2"
  const t = out.ref
  if (t !== undefined && t !== null) {
    const ok = t.source === "tmdb" && t.season >= 0 && t.season <= 1000 && (t.episode === undefined || (t.episode >= 0 && t.episode <= 10000))
    if (!ok || Object.keys(t).some((k) => !["source", "season", "episode"].includes(k))) return "asset ref shape"
  }
  return null
}

/** 호스트 필드 검증(경로·sort·label·confidence) — series-mapper 하네스와 같은 규칙, `ref` 는 따로 본다 */
export function stripRefs(out) {
  if (out === null) return null
  const { ref, ...rest } = out
  return { ...rest, path: out.path.map(({ ref: r, ...n }) => n) }
}

const sameRef = (a, b) => JSON.stringify(a) === JSON.stringify(b)
/** 코퍼스 기대 `ref`({type,id,review?} | null | "omit") → 플러그인 출력 형태 */
const expectedRef = (e) => (e === "omit" ? undefined : e === null ? null : { source: "tmdb", type: e.type, id: e.id, ...(e.review ? { review: true } : {}) })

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
    const { run, state } = loadPlugin(TMDB_DIR, "fixture", fixtures)
    state.input = c.input
    state.settings = c.settings ?? {}
    let out
    try {
      out = run()
    } catch (e) {
      problems.push(`${c.id} threw ${e && e.message}`)
      out = null
    }
    if (state.calls > MAX_HOST_CALLS) problems.push(`${c.id} ${state.calls} host calls (> ${MAX_HOST_CALLS})`)
    const v = out && (contractViolation(stripRefs(out), 2) || refViolation(out))
    if (v) problems.push(`${c.id} output contract: ${v}`)
    const got = out ? { ref0: out.path[0].ref === undefined ? "omit" : out.path[0].ref, ref1: out.path[1]?.ref ?? null, top: out.ref ?? null, searches: state.searches.length } : null
    snap[c.id] = got

    const e = c.expected
    const diff = []
    if (!out) diff.push("null result")
    else {
      if (!sameRef(got.ref0 === "omit" ? undefined : got.ref0, expectedRef(e.ref))) diff.push(`ref ${JSON.stringify(got.ref0)} != ${JSON.stringify(e.ref)}`)
      const seasonExpected = e.season !== undefined ? { source: "tmdb", season: e.season } : null
      if (!sameRef(got.ref1, seasonExpected)) diff.push(`season ref ${JSON.stringify(got.ref1)} != ${JSON.stringify(seasonExpected)}`)
      const topExpected = e.season !== undefined && e.episode !== undefined ? { source: "tmdb", season: e.season, episode: e.episode } : null
      if (!sameRef(got.top, topExpected)) diff.push(`asset ref ${JSON.stringify(got.top)} != ${JSON.stringify(topExpected)}`)
      if (e.searchCalls !== undefined && got.searches !== e.searchCalls) diff.push(`search calls ${got.searches} != ${e.searchCalls}`)
      if (e.searchCalls === 0) {
        m.noCallTotal++
        if (got.searches === 0) m.noCallOk++
      }
    }
    m.exact.total++
    if (diff.length === 0) m.exact.ok++
    else failures.push(`${c.id}  ${c.input.relPath ?? c.input.fileName}\n      ${diff.join("\n      ")}`)

    // TV high 비율: 검색으로 판단한 TV 사례만(제외·ID 태그 제외)
    const searched = e.searchCalls !== 0
    if (c.kind === "tv" && searched && out) {
      m.scored++
      const r = got.ref0
      if (r === "omit") m.omit++
      else if (r === null) m.none++
      else if (r.review) m.review++
      else {
        m.auto++
        if (e.ref && !e.ref.review && e.ref.id === r.id && e.ref.type === r.type) m.autoRight++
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
    for (const id of new Set([...Object.keys(old), ...Object.keys(snap)])) if (JSON.stringify(old[id]) !== JSON.stringify(snap[id])) snapshotDiffs.push(id)
  }
  if (group.cases.length < MIN_CASES) problems.push(`corpus has ${group.cases.length} cases (< ${MIN_CASES})`)
  return { metrics: m, cases: group.cases.length, failures, problems, snapshotDiffs }
}

/**
 * series-mapper 코퍼스 전체: 같은 입력에 대해 tmdb-mapper(오라클 응답: 질의마다 정확 일치 1건)와 series-mapper 2.0.0 의 경로·정렬·라벨·신뢰도가 같은지,
 * 같은 1단 key 의 `ref` 가 하나뿐인지(E7), 호스트 호출 수가 예산 이내인지 본다. 하나의 플러그인 인스턴스로 전체를 돌려 워커 수명처럼 메모가 쌓이게 한다.
 */
export function runCorpusParity() {
  const dir = join(SERIES_DIR, "test", "corpus")
  const files = readdirSync(dir).filter((f) => f.endsWith(".json")).sort()
  const tm = loadPlugin(TMDB_DIR, "oracle")
  const sm = loadPlugin(SERIES_DIR, "none")
  const res = { cases: 0, mismatches: [], problems: [], keyRefs: new Map(), seasonRefs: new Map(), linked: 0, nulls: 0, omitted: 0, results: 0, maxCalls: 0 }
  for (const f of files) {
    for (const c of readJson(join(dir, f)).cases) {
      res.cases++
      for (const p of [tm, sm]) {
        p.state.input = c.input
        p.state.calls = 0
        p.state.searches = []
      }
      let a
      let b
      try {
        a = tm.run()
        b = sm.run()
      } catch (e) {
        res.problems.push(`${c.id} threw ${e && e.message}`)
        continue
      }
      res.maxCalls = Math.max(res.maxCalls, tm.state.calls)
      if (tm.state.calls > MAX_HOST_CALLS) res.problems.push(`${c.id} ${tm.state.calls} host calls (> ${MAX_HOST_CALLS})`)
      if (JSON.stringify(stripRefs(a)) !== JSON.stringify(b)) res.mismatches.push(`${f}:${c.id}`)
      if (b !== null && JSON.stringify(b).includes("\"ref\"")) res.problems.push(`${c.id} ref key emitted without meta.tmdb`)
      if (a) {
        res.results++
        const v = contractViolation(stripRefs(a), 2) || refViolation(a)
        if (v) res.problems.push(`${c.id} output contract: ${v}`)
        const r = a.path[0].ref
        if (r === undefined) res.omitted++
        else if (r === null) res.nulls++
        else res.linked++
        const k = a.path[0].key
        const set = res.keyRefs.get(k) ?? new Set()
        set.add(JSON.stringify(r ?? null))
        res.keyRefs.set(k, set)
        if (a.path[1]) {
          const sk = `${k}>${a.path[1].key}`
          const ss = res.seasonRefs.get(sk) ?? new Set()
          ss.add(JSON.stringify(a.path[1].ref ?? null))
          res.seasonRefs.set(sk, ss)
        }
      }
    }
  }
  res.inconsistent = [...res.keyRefs].filter(([, s]) => s.size > 1).map(([k]) => k)
  res.inconsistentSeasons = [...res.seasonRefs].filter(([, s]) => s.size > 1).map(([k]) => k)
  return res
}

function main() {
  const update = process.argv.includes("--update")
  const r = runTmdbCases({ update })
  const p = runCorpusParity()
  const m = r.metrics
  const pct = (a, b) => (b === 0 ? "n/a" : `${((a / b) * 100).toFixed(1)}%`)
  console.log(`tmdb-mapper accuracy — dev V8 harness (node:vm), SYNTHETIC multi responses (incl. ${m.persons} person items), zero real HTTP. NOT real TMDB accuracy.`)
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
  console.log(`\n[2] series-mapper corpus parity (oracle host: one exact candidate per query): ${p.cases} cases, ${p.results} structured results`)
  console.log(`  path/sort/label/confidence == series-mapper 2.0.0: ${p.cases - p.mismatches.length}/${p.cases}`)
  console.log(`  linked ${p.linked} · ref null ${p.nulls} · ref omitted ${p.omitted} · max host calls ${p.maxCalls} (budget ${MAX_HOST_CALLS})`)
  console.log(`  same depth-1 key with different ref (E7): ${p.inconsistent.length} · season refs: ${p.inconsistentSeasons.length}`)
  if (p.mismatches.length || p.inconsistent.length || p.inconsistentSeasons.length) fail = true
  if (r.failures.length) {
    fail = true
    console.log(`\nMismatches (${r.failures.length}):`)
    for (const x of r.failures) console.log(`  ${x}`)
  }
  for (const [label, list] of [["Parity mismatches", p.mismatches], ["E7 key inconsistencies", p.inconsistent], ["E7 season inconsistencies", p.inconsistentSeasons]]) {
    if (list.length) console.log(`\n${label} (${list.length}): ${list.slice(0, 30).join(", ")}`)
  }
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
