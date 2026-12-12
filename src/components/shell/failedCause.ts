import type { TFunction } from "i18next"
import { aiErrorText } from "@/components/ai/labels"
import type { FailureListKind, ProcessingFailureCode } from "@/lib/ipc-contract"

const PROCESSING_CODES: readonly string[] = ["tool_missing", "timeout", "unreadable", "corrupt", "too_large", "unsupported", "encode_failed", "other"] satisfies readonly ProcessingFailureCode[]

/**
 * 실패 목록 `code` 의 사용자 문구. 메타·썸네일·해시는 상세 패널과 같은 `processingError.*`, AI 는 `aiErrorText`.
 * 알 수 없는 코드는 일반 문구(`other` / `ai.error.unknown`)로 떨어진다 — 원문은 받지 않는다.
 */
export function failedCauseText(t: TFunction, kind: FailureListKind, code: string): string {
  if (kind === "ai") return aiErrorText(t, code)
  return t(`processingError.${PROCESSING_CODES.includes(code) ? code : "other"}`)
}
