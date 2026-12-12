// Categories: Business rule (T-ui-ipc-dismiss-02 — Rust 직렬화 fixture ↔ TS 계약 타입)
// 공유 fixture: `src-tauri/src/job_dismiss_ipc_fixture.json` (Rust T-ipc-dismiss-01 이 같은 파일과 직렬화 결과를 대조한다).
// 상대 경로 import — `/src-tauri/...` 절대 glob 은 vite watch ignore 로 조용히 빈 결과가 된다.
import { describe, expect, it } from "vitest"
import fixtureJson from "../../src-tauri/src/job_dismiss_ipc_fixture.json"
import type { CancelPendingResult, DismissFailedResult, FailedListPage, JobKind } from "./ipc-contract"

const JOB_KINDS: Record<JobKind, true> = { scan: true, meta: true, thumb: true, hash: true, index: true, ai: true, scene: true, plugin: true }
const SUMMARY_KEYS = ["counts", "paused", "pausedKinds", "retryable", "scan", "scanErrors", "totalAssets"]

const fx = fixtureJson as unknown as {
  cancelPendingResult: CancelPendingResult
  failedListPage: FailedListPage
  dismissFailedResult: DismissFailedResult
}

function expectCount(v: unknown) {
  expect(Number.isInteger(v) && (v as number) >= 0).toBe(true)
}

function expectSummary(s: CancelPendingResult["summary"]) {
  expect(Object.keys(s).sort()).toEqual(SUMMARY_KEYS)
  expect(s.pausedKinds.every((k) => k in JOB_KINDS)).toBe(true)
  for (const k of Object.keys(s.counts)) expect(k in JOB_KINDS).toBe(true)
  expect(Object.keys(s.retryable).length).toBeGreaterThan(0)
  for (const [k, n] of Object.entries(s.retryable)) {
    expect(k in JOB_KINDS && k !== "scan").toBe(true)
    expectCount(n)
  }
}

describe("job dismiss shared fixture", () => {
  it("T-ui-ipc-dismiss-02 [Business rule] the Rust fixture loads and satisfies the TS contract types", () => {
    // Assert: 로드됐는가 (빈 결과로 조용히 통과하지 않게)
    expect(Object.keys(fx).sort()).toEqual(["cancelPendingResult", "dismissFailedResult", "failedListPage"])

    const c = fx.cancelPendingResult
    expect(Object.keys(c).sort()).toEqual(["removed", "summary"])
    expectCount(c.removed)
    expectSummary(c.summary)

    const d = fx.dismissFailedResult
    expect(Object.keys(d).sort()).toEqual(["dismissed", "skipped", "summary"])
    expectCount(d.dismissed)
    expectCount(d.skipped)
    expectSummary(d.summary)

    const p = fx.failedListPage
    expect(Object.keys(p).sort()).toEqual(["items", "nextCursor", "total"])
    expect(p.items.length).toBeGreaterThan(0)
    expectCount(p.total)
    expect(p.nextCursor === null || typeof p.nextCursor === "number").toBe(true)
    for (const row of p.items) {
      expect(Object.keys(row).sort()).toEqual(["assetId", "code", "failedAt", "fileName", "offline"])
      expect(Number.isInteger(row.assetId) && row.assetId > 0).toBe(true)
      expect(row.fileName === null || typeof row.fileName === "string").toBe(true)
      expect(typeof row.code).toBe("string")
      expectCount(row.failedAt)
      expect(typeof row.offline).toBe("boolean")
      // basename 만 — 경로 구분자 없음
      if (row.fileName !== null) expect(/[\\/]/.test(row.fileName)).toBe(false)
    }
    // keyset: 오름차순, 다음 커서 = 마지막 assetId
    const ids = p.items.map((r) => r.assetId)
    expect([...ids].sort((a, b) => a - b)).toEqual(ids)
    expect(p.nextCursor).toBe(ids[ids.length - 1])
  })
})
