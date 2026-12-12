// Categories: Business rule (T-ui-ipc-jobretry-03 — Rust 직렬화 fixture ↔ TS 계약 타입)
// 공유 fixture: `src-tauri/src/job_retry_ipc_fixture.json` (Rust T-jobretry-23 이 같은 파일과 직렬화 결과를 대조한다).
// 상대 경로 import — `/src-tauri/...` 절대 glob 은 vite watch ignore 로 조용히 빈 결과가 된다.
import { describe, expect, it } from "vitest"
import fixtureJson from "../../src-tauri/src/job_retry_ipc_fixture.json"
import type {
  JobCounts,
  JobKind,
  JobSummary,
  ProcessingFailure,
  ProcessingFailureCode,
  ProcessingKind,
  ProcessingRetryResult,
  RetryFailedResult,
} from "./ipc-contract"

// 타입 유니온과 키 집합이 정확히 같아야 컴파일된다 — 유니온이 바뀌면 이 표도 바뀌어야 한다
const FAILURE_CODES: Record<ProcessingFailureCode, true> = {
  tool_missing: true,
  timeout: true,
  unreadable: true,
  corrupt: true,
  too_large: true,
  unsupported: true,
  encode_failed: true,
  other: true,
}
const PROCESSING_KINDS: Record<ProcessingKind, true> = { meta: true, thumb: true, hash: true }
const JOB_KINDS: Record<JobKind, true> = {
  scan: true,
  meta: true,
  thumb: true,
  hash: true,
  index: true,
  ai: true,
  scene: true,
  plugin: true,
}
const SUMMARY_KEYS = ["counts", "paused", "pausedKinds", "retryable", "scan", "scanErrors", "totalAssets"]

// JSON 리터럴은 문자열 유니온을 `string` 으로 넓혀 추론하므로 계약 타입으로 단언한 뒤 런타임 키·값을 검사한다
const fx = fixtureJson as unknown as {
  retryFailedResult: RetryFailedResult
  processingRetryResult: ProcessingRetryResult
  processingFailures: ProcessingFailure[]
}

function expectCount(v: unknown) {
  expect(Number.isInteger(v) && (v as number) >= 0).toBe(true)
}

describe("job retry shared fixture", () => {
  it("T-ui-ipc-jobretry-03 [Business rule] the Rust fixture loads and satisfies the TS contract types", () => {
    // Assert: 로드됐는가 (빈 결과로 조용히 통과하지 않게)
    expect(Object.keys(fx).sort()).toEqual(["processingFailures", "processingRetryResult", "retryFailedResult"])

    // RetryFailedResult — reset 은 JobKind 키만, scan 키 없음 (scan 은 재시도 대상이 아니다)
    const r = fx.retryFailedResult
    // skipped 는 assetIds 지정 재시도에서만 오는 선택 필드 — 있으면 건수여야 한다
    expect(Object.keys(r).filter((k) => k !== "skipped").sort()).toEqual(["reset", "summary"])
    if (r.skipped !== undefined) expectCount(r.skipped)
    expect(Object.keys(r.reset).length).toBeGreaterThan(0)
    for (const [k, n] of Object.entries(r.reset)) {
      expect(k in JOB_KINDS && k !== "scan").toBe(true)
      expectCount(n)
    }

    // JobSummary — 새 필드 scanErrors / retryable 포함, 누락·추가 키 없음
    const s: JobSummary = r.summary
    expect(Object.keys(s).sort()).toEqual(SUMMARY_KEYS)
    expect(typeof s.paused).toBe("boolean")
    expect(s.pausedKinds.every((k) => k in JOB_KINDS)).toBe(true)
    expect(s.scan).toBeNull()
    expectCount(s.totalAssets)
    expectCount(s.scanErrors)
    // 요약 counts 는 Rust 가 존재하는 종류만 실을 수 있어 fixture 는 일부 키만 가진다 — 있는 키는 JobKind·JobCounts 형태여야 한다
    for (const [k, c] of Object.entries(s.counts)) {
      expect(k in JOB_KINDS).toBe(true)
      expect(Object.keys(c as JobCounts).sort()).toEqual(["failed", "pending", "running"])
      Object.values(c as JobCounts).forEach(expectCount)
    }
    expect(Object.keys(s.retryable).length).toBeGreaterThan(0)
    for (const [k, n] of Object.entries(s.retryable)) {
      expect(k in JOB_KINDS && k !== "scan").toBe(true)
      expectCount(n)
    }

    // ProcessingRetryResult — boolean 3개 정확히
    const p: ProcessingRetryResult = fx.processingRetryResult
    expect(Object.keys(p).sort()).toEqual(["hash", "meta", "thumb"])
    expect(Object.values(p).every((v) => typeof v === "boolean")).toBe(true)

    // ProcessingFailure[] — kind·code 가 TS 유니온 안, 키는 정확히 2개
    expect(fx.processingFailures.length).toBeGreaterThan(0)
    for (const f of fx.processingFailures) {
      expect(Object.keys(f).sort()).toEqual(["code", "kind"])
      expect(f.kind in PROCESSING_KINDS).toBe(true)
      expect(f.code in FAILURE_CODES).toBe(true)
    }
  })
})
