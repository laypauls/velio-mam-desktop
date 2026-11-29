/** 찾기 정규화 — NFC(한글 자모 조합 차이)·대소문자 무시 */
export function normalizeFind(s: string): string {
  return s.normalize("NFC").toLowerCase()
}

/** 질의가 들어 있는 구간 인덱스(오름차순). 빈 질의는 일치 없음 */
export function findSegmentMatches(texts: readonly string[], query: string): number[] {
  const q = normalizeFind(query.trim())
  if (q === "") return []
  const out: number[] = []
  texts.forEach((t, i) => {
    if (normalizeFind(t).includes(q)) out.push(i)
  })
  return out
}

/** 한 구간 안에서 질의가 차지하는 [시작, 끝) 범위(NFC 로 정규화한 텍스트 기준) */
export function findRanges(text: string, query: string): [number, number][] {
  const q = normalizeFind(query.trim())
  if (q === "") return []
  const lower = normalizeFind(text)
  const out: [number, number][] = []
  for (let i = lower.indexOf(q); i >= 0; i = lower.indexOf(q, i + q.length)) out.push([i, i + q.length])
  return out
}

/** 순환 이동 — 일치가 없으면 -1 */
export function stepMatch(current: number, count: number, delta: 1 | -1): number {
  if (count === 0) return -1
  return (current + delta + count) % count
}

/** 내보내기 기본 파일명 — `원본이름.언어.형식` (확장자를 뗀 원본 이름) */
export function defaultSubtitleName(fileName: string, language: string | null, format: "srt" | "vtt"): string {
  const dot = fileName.lastIndexOf(".")
  const stem = dot > 0 ? fileName.slice(0, dot) : fileName
  return language ? `${stem}.${language}.${format}` : `${stem}.${format}`
}
