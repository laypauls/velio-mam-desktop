/** 접힌 줄의 「변경됨」 판정 — 기본값을 아직 모르거나(조회 중·실패 = undefined) 값이 같으면 false. */
export function anyChanged(pairs: ReadonlyArray<readonly [current: unknown, fallback: unknown]>): boolean {
  return pairs.some(([current, fallback]) => fallback !== undefined && !Object.is(current, fallback))
}
