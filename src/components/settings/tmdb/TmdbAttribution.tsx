import tmdbLogo from "@/assets/tmdb/tmdb-logo-blue-short.svg"
import { cn } from "@/lib/utils"

/**
 * TMDB 이용 고지 — 약관이 요구하는 원문(영어)이다. **번역하지 않는다**(번역 키를 쓰지 않는 이유).
 * 승인 로고(`src/assets/tmdb/tmdb-logo-blue-short.svg`, TMDB 공식 "Alt short blue")는 원본 그대로 쓴다 — 색·비율·잘라내기 변경 금지.
 * 앱 자체 로고보다 눈에 덜 띄도록 작게(h-3) 표시한다. 번들 에셋이라 CSP `img-src 'self'`(또는 `data:`)로 허용된다.
 * 설정 > 플러그인 카드와 설정 > 일반 > 앱 정보에서 함께 쓴다.
 */
export const TMDB_ATTRIBUTION_TEXT = "This application uses TMDB and the TMDB APIs but is not endorsed, certified, or otherwise approved by TMDB."

export function TmdbAttribution({ className }: { className?: string }) {
  return (
    <div className={cn("flex flex-col items-start gap-1.5", className)}>
      <img src={tmdbLogo} alt="TMDB" className="h-3 w-auto" />
      <p lang="en" className="text-xs text-muted-foreground">
        {TMDB_ATTRIBUTION_TEXT}
      </p>
    </div>
  )
}
