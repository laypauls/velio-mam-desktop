import { errorKey, isCommandError } from "@/lib/errors"

/**
 * TMDB 화면의 오류 문구 키 — 공용 `errors.offline`(저장 장치)·`errors.provider_error`(외부 AI)는 문구가 맞지 않아
 * 이 두 코드만 TMDB 전용 문구(`tmdb.error.*`)로 바꾼다. 그 밖(`meta_consent_required`·`meta_config`·`invalid_input` …)은 공용 키를 그대로 쓴다.
 */
export function tmdbErrorKey(e: unknown): string {
  if (isCommandError(e)) {
    if (e.code === "offline") return "tmdb.error.offline"
    if (e.code === "provider_error") return "tmdb.error.unavailable"
  }
  return errorKey(e)
}
