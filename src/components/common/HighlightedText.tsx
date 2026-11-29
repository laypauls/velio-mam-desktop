import { Fragment } from "react"

interface Props {
  text: string
  /** `text` 안 UTF-16 [시작, 끝) 범위 — 겹치거나 순서가 어긋나도 안전하게 보정한다 */
  highlights: readonly (readonly [number, number])[]
}

/** 정렬·겹침 합침·범위 보정을 거친 [시작, 끝) 목록 */
export function normalizeRanges(length: number, ranges: readonly (readonly [number, number])[]): [number, number][] {
  const sorted = ranges
    .map(([a, b]): [number, number] => [Math.max(0, Math.min(a, length)), Math.max(0, Math.min(b, length))])
    .filter(([a, b]) => b > a)
    .sort((x, y) => x[0] - y[0])
  const out: [number, number][] = []
  for (const r of sorted) {
    const last = out[out.length - 1]
    if (last && r[0] <= last[1]) last[1] = Math.max(last[1], r[1])
    else out.push(r)
  }
  return out
}

/**
 * 텍스트 노드 + `<mark>` 로만 그리는 강조 — HTML 로 해석하지 않으므로 `<script>` 같은 문자열도 글자 그대로 보인다.
 * 서로게이트 쌍 한가운데를 가르는 범위도 문자열 슬라이스로만 쓰므로 렌더는 안전하다.
 */
export function HighlightedText({ text, highlights }: Props) {
  const parts: React.ReactNode[] = []
  let at = 0
  normalizeRanges(text.length, highlights).forEach(([a, b], i) => {
    if (a > at) parts.push(<Fragment key={`t${i}`}>{text.slice(at, a)}</Fragment>)
    parts.push(
      <mark key={`m${i}`} className="rounded-sm bg-primary/25 px-0.5 text-foreground">
        {text.slice(a, b)}
      </mark>
    )
    at = b
  })
  if (at < text.length) parts.push(<Fragment key="end">{text.slice(at)}</Fragment>)
  return <>{parts}</>
}
