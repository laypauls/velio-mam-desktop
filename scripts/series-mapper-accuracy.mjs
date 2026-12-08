// series-mapper 정확도 리포트 — 개발용 빠른 반복 도구 (dev inner loop).
//
// 주의: 이 스크립트는 Node(V8)의 `node:vm` 에서 main.js 를 돌린다. 실제 플러그인은 QuickJS-NG 워커에서 돌아가므로
// 정규식·유니코드·정렬 동작이 미세하게 다를 수 있다. **권위 있는 실행은 Rust 시험(`T-pseries-*`)이 실제 QuickJS 워커로
// 같은 코퍼스를 돌리는 것**이다 (항목 [H] 2단계 — 런타임이 structure provider 를 지원한 뒤). 이 수치는 근거로 쓰지 않는다.
// NOTE: fast dev loop under V8 (`node:vm`). The authoritative run is the Rust test through the real QuickJS worker (item [H] phase 2).
//
// 사용: node scripts/series-mapper-accuracy.mjs [--update] [--verbose]
//   --update   test/snapshots/*.json 을 현재 결과로 다시 쓴다 (스냅샷이 없으면 비교 대신 작성)
//   --verbose  틀린 사례뿐 아니라 모든 필드별 내역을 출력
// 종료 코드: 목표 미달·스냅샷 변경·출력 계약 위반·호스트 호출 예산 초과 중 하나라도 있으면 1.

import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs"
import { dirname, join, resolve } from "node:path"
import { fileURLToPath, pathToFileURL } from "node:url"
import vm from "node:vm"

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..")
const PLUGIN_DIR = join(ROOT, "bundled-plugins", "series-mapper")

/** 목표 정확도 (계획 단계 6: TV 시리즈 key·회차 95%, 영화 key 90%) */
export const TARGETS = {
  tvSeriesKey: 0.95,
  tvEpisode: 0.95,
  tvSeason: 0.95,
  movieKey: 0.9,
  decision: 0.95, // null / 분류 여부
  review: 0.9, // 확인 필요 여부
}
export const MIN_CASES = 150
const PROVIDER = "series" // 구성 1개 — TV·영화를 구분하지 않는다
const MAX_HOST_CALLS = 3 // settings.get + asset.get + asset.siblings (4.0.0~: no meta.status — TMDB moved to app.velio.tmdb)
const ALLOWED_METHODS = new Set(["settings.get", "asset.get", "asset.siblings"])

/** @param {string} p */
const readJson = (p) => JSON.parse(readFileSync(p, "utf8").replace(/\r\n/g, "\n"))

function loadManifest() {
  const m = readJson(join(PLUGIN_DIR, "plugin.json"))
  const min = {}
  for (const s of m.contributes.providers.structure) min[s.id] = s.minConfidence ?? 0.6
  return { min, structure: m.contributes.providers.structure }
}

/**
 * main.js 를 stub `mam` 과 함께 로드해 provider 핸들러 맵을 돌려준다. `scriptPath` 를 주면 그 파일을 로드한다(3.0.0 원본과의 비교용).
 * 허용 목록 밖 호스트 메서드(`meta.*` 포함)는 `unknown_method` 로 던지고 `state.methods` 에 기록한다.
 * @param {string} [scriptPath]
 */
export function loadPlugin(scriptPath = join(PLUGIN_DIR, "main.js")) {
  const handlers = {}
  const state = { current: null, calls: 0, methods: new Set() }
  const mam = {
    providers: { register: (id, fn) => void (handlers[id] = fn) },
    commands: { register() {} },
    log: { debug() {}, info() {}, warn() {}, error() {} },
    host: {
      call(method, params) {
        state.calls++
        state.methods.add(method)
        const inp = state.current
        if (method === "settings.get") {
          // 기본(빈) 설정 — 실제 호스트처럼 ifRevision 이 같으면 값을 싣지 않는다
          const revision = "0123456789abcdef"
          return params?.ifRevision === revision ? { unchanged: true, revision } : { values: {}, revision }
        }
        if (method === "asset.get") {
          const info = { assetId: params.assetId, mediaType: "video", status: "active", availability: "online", presence: "present", fileName: inp.fileName, sizeBytes: inp.sizeBytes ?? null }
          if (inp.relPath !== undefined) info.relPath = inp.relPath
          return info
        }
        if (method === "asset.siblings") {
          if (inp.siblingsError) throw Object.assign(new Error("denied"), { code: inp.siblingsError })
          return { items: (inp.siblings ?? []).map((s, i) => ({ assetId: 1000 + i, fileName: s.fileName, sizeBytes: s.sizeBytes ?? null, mediaType: s.mediaType ?? "video" })), truncated: !!inp.truncated }
        }
        throw Object.assign(new Error("unknown_method"), { code: "unknown_method" })
      },
    },
  }
  vm.runInNewContext(readFileSync(scriptPath, "utf8"), { mam }, { filename: "main.js" })
  return { handlers, state }
}

/** 시즌 노드·자산 `attrs` 가 호스트 검증(shape `series`)을 통과할 모양인가 — 어긋나면 사유 */
function attrsViolation(out) {
  const int = (v, max) => Number.isInteger(v) && v >= 0 && v <= max
  for (const [i, n] of out.path.entries()) {
    if (n.ref !== undefined) return "ref"
    if (n.attrs === undefined) continue
    if (i !== 1) return "node attrs position"
    if (n.attrs === null || Object.keys(n.attrs).join(",") !== "season" || !int(n.attrs.season, 1000)) return "node attrs shape"
  }
  const a = out.attrs
  if (a === undefined) return null
  if (a === null || Object.keys(a).some((k) => k !== "season" && k !== "episode") || !int(a.season, 1000) || (a.episode !== undefined && !int(a.episode, 10000))) return "asset attrs shape"
  return null
}

/** 호스트가 거부할 출력(구성 계약 위반) 검사 — 어긋나면 사유 문자열 */
export function contractViolation(out, maxDepth) {
  if (out === null) return null
  const isSort = (v) => v === undefined || (typeof v === "string" ? v.length <= 64 : Number.isInteger(v) && v >= 0 && v <= 999999999)
  const bad = /[\u0000-\u001f\u007f]/
  if (!Array.isArray(out.path) || out.path.length < 1 || out.path.length > maxDepth) return "path length"
  for (const n of out.path) {
    if (typeof n.key !== "string" || n.key.trim() !== n.key || [...n.key].length < 1 || [...n.key].length > 128 || bad.test(n.key)) return "key"
    if (typeof n.title !== "string" || [...n.title].length < 1 || [...n.title].length > 200 || bad.test(n.title)) return "title"
    if (!isSort(n.sort)) return "node sort"
    if (n.ref !== undefined) return "ref"
    if (Object.keys(n).some((k) => !["key", "title", "sort", "attrs"].includes(k))) return "unknown node field"
  }
  const av = attrsViolation(out)
  if (av) return av
  if (!isSort(out.sort)) return "sort"
  if (out.label !== undefined && (typeof out.label !== "string" || [...out.label].length > 200 || bad.test(out.label))) return "label"
  if (out.confidence !== undefined && !(out.confidence >= 0 && out.confidence <= 1)) return "confidence"
  const allowed = new Set(["path", "sort", "label", "confidence", "attrs"])
  if (Object.keys(out).some((k) => !allowed.has(k))) return "unknown field"
  return null
}

function loadCorpus() {
  const dir = join(PLUGIN_DIR, "test", "corpus")
  return readdirSync(dir)
    .filter((f) => f.endsWith(".json"))
    .sort()
    .map((f) => ({ file: f, ...readJson(join(dir, f)) }))
}

const ratio = (c) => (c.total === 0 ? 1 : c.ok / c.total)
const counter = () => ({ ok: 0, total: 0 })
const hit = (c, ok) => {
  c.total++
  if (ok) c.ok++
}
const keyOf = (r) => (r ? r.path[0].key : null)
const seasonOf = (r) => (r && r.path[1] ? r.path[1].key : null)

/**
 * 코퍼스 전체 실행. `update` 면 스냅샷을 새로 쓴다.
 * @returns {{ fields: Record<string, {ok:number,total:number}>, failures: string[], problems: string[], cases: number, byCategory: Record<string, number>, snapshotDiffs: string[] }}
 */
export function runAccuracy({ update = false, verbose = false } = {}) {
  const { min, structure } = loadManifest()
  const depth = Object.fromEntries(structure.map((s) => [s.id, s.maxDepth]))
  const { handlers, state } = loadPlugin()
  const corpus = loadCorpus()
  const f = { tvSeriesKey: counter(), tvEpisode: counter(), tvSeason: counter(), tvTitle: counter(), movieKey: counter(), movieSort: counter(), decision: counter(), review: counter() }
  const failures = []
  const problems = []
  const snapshotDiffs = []
  const byCategory = {}
  const ids = new Set()
  let cases = 0

  for (const group of corpus) {
    const snap = {}
    byCategory[group.category ?? group.file] = group.cases.length
    for (const c of group.cases) {
      cases++
      if (ids.has(c.id)) problems.push(`duplicate id ${c.id}`)
      ids.add(c.id)
      const got = {}
      for (const p of [PROVIDER]) {
        state.current = c.input
        state.calls = 0
        let out
        try {
          out = handlers[p]({ assetId: 1, kind: "structure", revision: 1 }) ?? null
        } catch (e) {
          problems.push(`${c.id} [${p}] threw ${e && e.message}`)
          out = null
        }
        if (state.calls > MAX_HOST_CALLS) problems.push(`${c.id} [${p}] ${state.calls} host calls (> ${MAX_HOST_CALLS})`)
        if (out !== null && JSON.stringify(out).includes("\"ref\"")) problems.push(`${c.id} [${p}] deprecated ref key emitted (4.0.0~ emits attrs only)`)
        for (const m of state.methods) if (!ALLOWED_METHODS.has(m)) problems.push(`${c.id} [${p}] unexpected host method ${m}`)
        const v = contractViolation(out, depth[p])
        if (v) problems.push(`${c.id} [${p}] output contract: ${v}`)
        got[p] = out
      }
      snap[c.id] = got

      const bad = []
      for (const p of [PROVIDER]) {
        const exp = c.expected[p] ?? null
        const g = got[p]
        hit(f.decision, exp === null ? g === null : g !== null)
        if (exp === null) {
          if (g !== null) bad.push(`${p}: expected null, got ${keyOf(g)}`)
          continue
        }
        const isTv = c.kind !== "movie" // 지표 구분용(구성은 하나): 사례의 kind — tv 는 시리즈·시즌·회차, movie 는 제목·정렬
        const keyOk = g !== null && keyOf(g) === exp.path[0].key
        hit(isTv ? f.tvSeriesKey : f.movieKey, keyOk)
        if (isTv) {
          hit(f.tvSeason, g !== null && seasonOf(g) === (exp.path[1] ? exp.path[1].key : null))
          hit(f.tvEpisode, g !== null && g.sort === exp.sort)
          hit(f.tvTitle, g !== null && g.path[0].title === exp.path[0].title)
        } else {
          hit(f.movieSort, g !== null && g.sort === exp.sort)
        }
        hit(f.review, g !== null && g.confidence < min[p] === !!exp.review)
        if (g === null) bad.push(`${p}: expected ${exp.path.map((n) => n.key).join(">")}#${exp.sort}, got null`)
        else {
          const diff = []
          if (!keyOk) diff.push(`key ${keyOf(g)} != ${exp.path[0].key}`)
          if (isTv && seasonOf(g) !== (exp.path[1] ? exp.path[1].key : null)) diff.push(`season ${seasonOf(g)} != ${exp.path[1] ? exp.path[1].key : null}`)
          if (g.sort !== exp.sort) diff.push(`sort ${g.sort} != ${exp.sort}`)
          if (isTv && g.path[0].title !== exp.path[0].title) diff.push(`title "${g.path[0].title}" != "${exp.path[0].title}"`)
          if (g.confidence < min[p] !== !!exp.review) diff.push(`review ${g.confidence < min[p]} != ${!!exp.review} (conf ${g.confidence})`)
          if (diff.length) bad.push(`${p}: ${diff.join("; ")}`)
        }
      }
      if (bad.length) failures.push(`${c.id}  ${c.input.relPath ?? c.input.fileName}\n      ${bad.join("\n      ")}`)
      else if (verbose) failures.push(`(ok) ${c.id}`)
    }

    const snapPath = join(PLUGIN_DIR, "test", "snapshots", group.file)
    if (update || !existsSync(snapPath)) {
      mkdirSync(dirname(snapPath), { recursive: true })
      // 사례 하나당 한 줄 — diff 로 회귀를 읽기 쉽게
      const lines = Object.entries(snap).map(([id, v]) => ` ${JSON.stringify(id)}: ${JSON.stringify(v)}`)
      writeFileSync(snapPath, `{\n${lines.join(",\n")}\n}\n`)
    } else {
      const old = readJson(snapPath)
      for (const id of new Set([...Object.keys(old), ...Object.keys(snap)])) {
        if (JSON.stringify(old[id]) !== JSON.stringify(snap[id])) snapshotDiffs.push(`${group.file}:${id}`)
      }
    }
  }
  if (cases < MIN_CASES) problems.push(`corpus has ${cases} cases (< ${MIN_CASES})`)
  return { fields: f, failures, problems, cases, byCategory, snapshotDiffs }
}

/** `attrs` 만 뺀 출력 — 3.0.0 의 TMDB 권한 없는 출력과 비교하기 위해 */
export function stripAttrs(out) {
  if (out === null) return null
  const { attrs, ...rest } = out
  return { ...rest, path: out.path.map(({ attrs: a, ...n }) => n) }
}

/**
 * 3.0.0 게이트(T-sm-08): 코퍼스 전체에서 현재 출력에서 `attrs` 만 뺀 값이 `test/baseline-3.0.0/`(3.0.0 의 TMDB 권한 없는 출력을 그대로 얼린 것)과 같은지,
 * `attrs` 가 시즌이 있는 경로에만 붙고 노드 key(`sNN`)와 같은 시즌 번호를 갖는지 본다. 스냅샷(`test/snapshots/`)과 달리 `--update` 로 다시 쓰지 않는다.
 * @param {string} [scriptPath] 비교 대상 main.js (기본: 현재 플러그인)
 */
export function runBaseline(scriptPath) {
  const dir = join(PLUGIN_DIR, "test", "baseline-3.0.0")
  const { handlers, state } = loadPlugin(scriptPath)
  const res = { cases: 0, files: 0, diffs: [], attrsCases: 0, attrsProblems: [] }
  for (const file of readdirSync(dir).filter((f) => f.endsWith(".json")).sort()) {
    res.files++
    const base = readJson(join(dir, file))
    const corpus = readJson(join(PLUGIN_DIR, "test", "corpus", file))
    for (const c of corpus.cases) {
      res.cases++
      state.current = c.input
      const out = handlers[PROVIDER]({ assetId: 1, kind: "structure", revision: 1 }) ?? null
      const expected = base[c.id]?.[PROVIDER]
      if (expected === undefined || JSON.stringify(stripAttrs(out)) !== JSON.stringify(expected)) res.diffs.push(`${file}:${c.id}`)
      if (out === null) continue
      const season = out.path[1]
      if (season === undefined) {
        if (out.attrs !== undefined || out.path[0].attrs !== undefined) res.attrsProblems.push(`${file}:${c.id} attrs without a season node`)
        continue
      }
      res.attrsCases++
      const n = Number(season.key.slice(1))
      if (!/^s\d{2,4}$/.test(season.key) || season.attrs?.season !== n || out.attrs?.season !== n || out.path[0].attrs !== undefined) res.attrsProblems.push(`${file}:${c.id} attrs season mismatch with node key ${season.key}`)
    }
  }
  return res
}

function main() {
  const update = process.argv.includes("--update")
  const verbose = process.argv.includes("--verbose")
  const r = runAccuracy({ update, verbose })
  const pct = (c) => `${(ratio(c) * 100).toFixed(1).padStart(5)}%  (${c.ok}/${c.total})`
  console.log(`series-mapper accuracy — dev V8 harness (node:vm), ${r.cases} cases. Authoritative run = Rust T-pseries-* on QuickJS.`)
  for (const [k, n] of Object.entries(r.byCategory)) console.log(`  corpus ${k}: ${n}`)
  console.log("")
  const rows = [
    ["TV series key", "tvSeriesKey"],
    ["TV season", "tvSeason"],
    ["TV episode (sort)", "tvEpisode"],
    ["TV series title", "tvTitle"],
    ["Movie series key", "movieKey"],
    ["Movie sort", "movieSort"],
    ["Decision (null vs classified)", "decision"],
    ["Review (확인 필요) flag", "review"],
  ]
  let fail = false
  for (const [label, k] of rows) {
    const target = TARGETS[k]
    const below = target !== undefined && ratio(r.fields[k]) < target
    if (below) fail = true
    console.log(`${label.padEnd(30)} ${pct(r.fields[k])}${target !== undefined ? `  target ${(target * 100).toFixed(0)}%${below ? "  << BELOW" : ""}` : ""}`)
  }
  if (r.failures.length) {
    console.log(`\nMismatches (${r.failures.filter((x) => !x.startsWith("(ok)")).length}):`)
    for (const x of r.failures) console.log(`  ${x}`)
  }
  const b = runBaseline()
  console.log(`\n3.0.0 baseline (attrs stripped): ${b.cases - b.diffs.length}/${b.cases} identical · attrs on ${b.attrsCases} season cases · attrs problems ${b.attrsProblems.length}`)
  for (const x of [...b.diffs, ...b.attrsProblems].slice(0, 50)) console.log(`  ${x}`)
  if (b.diffs.length || b.attrsProblems.length) fail = true
  if (r.problems.length) {
    fail = true
    console.log(`\nProblems (${r.problems.length}):`)
    for (const x of r.problems) console.log(`  ${x}`)
  }
  if (r.snapshotDiffs.length) {
    fail = true
    console.log(`\nSnapshot changed for ${r.snapshotDiffs.length} case(s) — review, then re-run with --update:`)
    for (const x of r.snapshotDiffs.slice(0, 50)) console.log(`  ${x}`)
  }
  if (update) console.log("\nSnapshots written.")
  process.exit(fail ? 1 : 0)
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) main()
