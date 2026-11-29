import type { AssetSummary } from "@/lib/ipc-contract"
import type { MomentHit, MomentPage } from "@/lib/ipc-contract-moments"

/** 파일 묶음을 접었을 때 보여 주는 장면 수 */
export const COLLAPSED_HITS = 3

export type SceneListRow =
  | { kind: "group"; key: string; asset: AssetSummary; hits: MomentHit[] }
  | { kind: "hit"; key: string; asset: AssetSummary; hit: MomentHit }
  | { kind: "more"; key: string; assetId: number; hidden: number; expanded: boolean }

/** 행 높이(px) — 가상 스크롤 추정값. 텍스트는 두 줄로 자르므로 고정 높이다 */
export const ROW_HEIGHT = { group: 64, hit: 68, more: 36 } as const

export const hitKey = (assetId: number, startMs: number) => `${assetId}:${startMs}`
/** 장면 행 옵션 id — listbox 의 `aria-activedescendant` 가 가리킨다 */
export const hitOptionId = (assetId: number, startMs: number) => `scene-opt-${assetId}-${startMs}`

/**
 * 받은 페이지들(파일 묶음 순서)을 가상 스크롤용 평면 행으로 펼친다 — 파일 헤더 → 장면 행(접힘 시 앞 3개) → "더 보기".
 * 묶음은 페이지를 넘어 쪼개지지 않으므로 페이지별로 독립 처리하고, 같은 파일이 다시 오면 건너뛴다(방어).
 */
export function buildSceneRows(pages: readonly MomentPage[], expanded: ReadonlySet<number>): SceneListRow[] {
  const rows: SceneListRow[] = []
  const seen = new Set<number>()
  for (const page of pages) {
    const byAsset = new Map<number, MomentHit[]>()
    for (const hit of page.items) byAsset.set(hit.assetId, [...(byAsset.get(hit.assetId) ?? []), hit])
    for (const asset of page.assets) {
      const hits = byAsset.get(asset.assetId)
      if (!hits || seen.has(asset.assetId)) continue
      seen.add(asset.assetId)
      const open = expanded.has(asset.assetId)
      rows.push({ kind: "group", key: `g${asset.assetId}`, asset, hits })
      for (const hit of open ? hits : hits.slice(0, COLLAPSED_HITS)) rows.push({ kind: "hit", key: hitKey(hit.assetId, hit.startMs), asset, hit })
      if (hits.length > COLLAPSED_HITS) rows.push({ kind: "more", key: `m${asset.assetId}`, assetId: asset.assetId, hidden: hits.length - COLLAPSED_HITS, expanded: open })
    }
  }
  return rows
}

/** 화살표로 이동할 수 있는 장면 행의 인덱스(평면 행 기준) */
export function hitIndexes(rows: readonly SceneListRow[]): number[] {
  const out: number[] = []
  rows.forEach((r, i) => {
    if (r.kind === "hit") out.push(i)
  })
  return out
}

/** 파일 전체 길이 대비 일치 위치(0~100%) — 길이를 모르면 막대를 그리지 않는다 */
export function heatPositions(hits: readonly MomentHit[], durationMs: number | null): number[] {
  if (durationMs === null || durationMs <= 0) return []
  return hits.map((h) => Math.min(100, Math.max(0, (h.startMs / durationMs) * 100)))
}

/** 이전·다음 장면 선택 대상 — 현재가 없거나 보이지 않으면 첫 장면 */
export function neighborHit(rows: readonly SceneListRow[], current: string | null, delta: 1 | -1): SceneListRow | null {
  const idx = hitIndexes(rows)
  if (idx.length === 0) return null
  const at = idx.findIndex((i) => (rows[i] as Extract<SceneListRow, { kind: "hit" }>).key === current)
  const next = at < 0 ? 0 : Math.min(idx.length - 1, Math.max(0, at + delta))
  return rows[idx[next]]
}
