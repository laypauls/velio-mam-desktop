import type {
  MomentCoverage,
  MomentHit,
  MomentPage,
  MomentScope,
  MomentSearchRequest,
  MomentsApi,
} from "@/lib/ipc-contract-moments"
import type { SearchFilters } from "@/lib/ipc-contract"
import type { MockCtx } from "./mock-ctx"
import { toSummary, type Rec } from "./mock-data"
import { capturedOf, cmdError, matchesFilters } from "./mock-search"

/** 시드 자막 구간 — mock 은 자산별 구간 목록을 그대로 검색한다 (병합·형태소 분석 없음) */
export interface MockMomentSeed {
  assetId: number
  startMs: number
  endMs: number
  text: string
}

export interface MockMomentsOptions {
  seeds?: MockMomentSeed[]
  /** true 면 검색·범위가 `index_not_ready` */
  notReady?: boolean
  /** `value` 를 올리면 그 전에 발급된 커서가 `invalid_input` 으로 거부된다 */
  generation?: { value: number }
  /** 이 접두로 시작하는 저장 경로는 관리 폴더 안 (`insideManagedFolder: true`) */
  managedPrefixes?: string[]
  /** 이 접두로 시작하는 저장 경로는 앱 데이터 폴더(MAMData·백업) 안 — `invalid_input` 으로 거부 */
  protectedPrefixes?: string[]
  /** 관리 폴더 안에 이미 있는 파일 경로 — 내보내기가 `invalid_input` 으로 거부된다 (새 파일만 허용) */
  existingFiles?: string[]
  /** `exportSubtitle` 이 이 코드로 reject */
  exportError?: "io" | "disk_full" | "not_found"
}

const MAX_RAW_HITS = 1000
const MAX_QUERY_CHARS = 200

/** 질의 단어(공백 분리, 대소문자 무시)가 텍스트에서 차지하는 UTF-16 범위 — 겹치면 합친다 */
export function highlightRanges(text: string, words: string[]): [number, number][] {
  const lower = text.toLowerCase()
  const raw: [number, number][] = []
  for (const w of words) {
    for (let i = lower.indexOf(w); i >= 0; i = lower.indexOf(w, i + w.length)) raw.push([i, i + w.length])
  }
  raw.sort((a, b) => a[0] - b[0])
  const out: [number, number][] = []
  for (const r of raw) {
    const last = out[out.length - 1]
    if (last && r[0] <= last[1]) last[1] = Math.max(last[1], r[1])
    else out.push([r[0], r[1]])
  }
  return out
}

/** 장면 검색 mock — 시드 구간을 단어 AND 로 찾아 파일별로 묶는다. 검증·커서 규칙은 백엔드(§2)를 따른다. */
export function createMockMoments({ rec, db, settings, wait, opts }: MockCtx): MomentsApi {
  const o = opts.moments ?? {}
  const seeds = o.seeds ?? []
  const generation = o.generation ?? { value: 0 }

  const recOrNull = (id: number): Rec | null => {
    try {
      return rec(id)
    } catch {
      return null
    }
  }
  const validateScope = (scope: MomentScope, filters: SearchFilters) => {
    if (filters.mediaTypes.length > 0) throw cmdError("invalid_input", "filters.mediaTypes must be empty")
    if (filters.folder !== null) throw cmdError("invalid_input", "filters.folder must be null")
    if (!["all", "video", "audio"].includes(scope.media)) throw cmdError("invalid_input", "scope.media")
  }
  const inScope = (r: Rec, scope: MomentScope, filters: SearchFilters): boolean => {
    if (r.type === "image") return false
    if (scope.media !== "all" && r.type !== scope.media) return false
    if (scope.excludedFolderIds.includes(r.folderId)) return false
    return matchesFilters(db(), r, filters, settings.capturedAtFallback)
  }
  const fingerprint = (req: MomentSearchRequest) =>
    btoa(unescape(encodeURIComponent(JSON.stringify([req.query.trim(), req.scope, req.filters, req.sort, req.mode ?? null, req.momentMinMs ?? null, req.momentMaxMs ?? null]))))

  return {
    searchMoments: async (req) => {
      await wait()
      const query = req.query.trim()
      if (query === "") throw cmdError("invalid_input", "query")
      if ([...query].length > MAX_QUERY_CHARS) throw cmdError("invalid_input", "query too long")
      if (!Number.isInteger(req.limit) || req.limit < 1 || req.limit > 100) throw cmdError("invalid_input", "limit must be 1..100")
      validateScope(req.scope, req.filters)
      const min = req.momentMinMs ?? null
      const max = req.momentMaxMs ?? null
      if ((min !== null && min < 0) || (max !== null && max < 0) || (min !== null && max !== null && min > max)) {
        throw cmdError("invalid_input", "moment length")
      }
      if (o.notReady) throw cmdError("index_not_ready", "segment index not ready")
      let offset = 0
      if (req.cursor) {
        const m = /^m1\.(\d+)\.([^.]+)\.(\d+)$/.exec(req.cursor)
        if (!m || Number(m[1]) !== generation.value || m[2] !== fingerprint(req)) throw cmdError("invalid_input", "stale cursor")
        offset = Number(m[3])
      }
      const words = query.toLowerCase().split(/\s+/)
      const groups = new Map<number, MomentHit[]>()
      let raw = 0
      for (const s of seeds) {
        const lower = s.text.toLowerCase()
        if (!words.every((w) => lower.includes(w))) continue
        const r = recOrNull(s.assetId)
        if (!r || !inScope(r, req.scope, req.filters)) continue
        const len = s.endMs - s.startMs
        if ((min !== null && len < min) || (max !== null && len > max)) continue
        if (raw++ >= MAX_RAW_HITS) continue
        const hit: MomentHit = { assetId: s.assetId, startMs: s.startMs, endMs: s.endMs, source: "subtitle", text: s.text, highlights: highlightRanges(s.text, words) }
        groups.set(s.assetId, [...(groups.get(s.assetId) ?? []), hit])
      }
      const score = (id: number) => groups.get(id)?.length ?? 0
      const order = [...groups.keys()].sort((a, b) => {
        if (req.sort === "fileName") return rec(a).nameLower.localeCompare(rec(b).nameLower) || a - b
        if (req.sort === "capturedAt") {
          const ca = capturedOf(rec(a), settings.capturedAtFallback)
          const cb = capturedOf(rec(b), settings.capturedAtFallback)
          if (ca === null || cb === null) return ca === cb ? a - b : ca === null ? 1 : -1
          return cb - ca || a - b
        }
        return score(b) - score(a) || a - b
      })
      const page = order.slice(offset, offset + req.limit)
      const items = page.flatMap((id) => (groups.get(id) ?? []).sort((x, y) => x.startMs - y.startMs))
      const next = offset + req.limit
      const out: MomentPage = {
        items,
        assets: page.map((id) => toSummary(rec(id))),
        total: [...groups.values()].reduce((n, g) => n + g.length, 0),
        totalFiles: order.length,
        totalIsCapped: raw >= MAX_RAW_HITS,
        nextCursor: next < order.length ? `m1.${generation.value}.${fingerprint(req)}.${next}` : null,
        tookMs: 1,
      }
      if (req.mode === "hybrid") out.degraded = true
      return out
    },
    momentCoverage: async (req): Promise<MomentCoverage> => {
      await wait()
      validateScope(req.scope, req.filters)
      if (o.notReady) throw cmdError("index_not_ready", "segment index not ready")
      const subtitled = new Set(seeds.map((s) => s.assetId))
      let total = 0
      let have = 0
      for (const r of db().recs) {
        if (r.status !== "active" || !inScope(r, req.scope, req.filters)) continue
        total++
        if (subtitled.has(r.id)) have++
      }
      return { subtitled: have, total }
    },
    exportSubtitle: async (assetId, format, path) => {
      await wait()
      rec(assetId)
      if (o.exportError) throw cmdError(o.exportError, "export failed")
      const mine = seeds.filter((s) => s.assetId === assetId)
      if (mine.length === 0) throw cmdError("not_found", "no transcript")
      if (!/^[A-Za-z]:\\[^<>:"|?*\0]+$/.test(path) || !path.toLowerCase().endsWith(`.${format}`)) throw cmdError("invalid_input", "path")
      const inside = (o.managedPrefixes ?? []).some((p) => path.toLowerCase().startsWith(p.toLowerCase()))
      if (inside && (o.existingFiles ?? []).some((f) => f.toLowerCase() === path.toLowerCase())) {
        throw cmdError("invalid_input", "exists_in_managed_folder")
      }
      if ((o.protectedPrefixes ?? []).some((p) => path.toLowerCase().startsWith(p.toLowerCase()))) {
        throw cmdError("invalid_input", "destPath is inside the app data folder")
      }
      return { bytesWritten: mine.reduce((n, s) => n + s.text.length + 30, 0), insideManagedFolder: inside }
    },
  }
}
