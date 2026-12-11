import type { TFunction } from "i18next"
import { Captions } from "lucide-react"
import { useTranslation } from "react-i18next"
import { languageText } from "@/components/ai/labels"
import {
  DropdownMenuCheckboxItem,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
} from "@/components/ui/dropdown-menu"
import type { SubtitleTrack } from "@/lib/ipc-contract"
import type { SubtitleUi } from "./useSubtitles"

/** Radix RadioGroup 값은 빈 문자열을 쓸 수 없다 — "자막 끄기" 는 sentinel 로 렌더하고 `null` 로 되돌린다 */
const OFF = "__off__"
const KNOWN_LANGUAGES = new Set(["ko", "en", "ja", "zh", "fr", "de", "es", "it", "pt", "ru", "vi", "th"])

/** 메뉴 항목 문구 — `한국어 (SMI)`, 같은 언어·형식이 겹치면 파일명을 덧붙인다 */
export function trackLabels(tracks: readonly SubtitleTrack[], t: TFunction): string[] {
  const keyOf = (x: SubtitleTrack) => `${x.language ?? ""}|${x.format}`
  const counts = new Map<string, number>()
  for (const x of tracks) counts.set(keyOf(x), (counts.get(keyOf(x)) ?? 0) + 1)
  const seen = new Map<string, number>()
  return tracks.map((x) => {
    const language = x.language === null ? t("viewer.subtitle.unknown") : KNOWN_LANGUAGES.has(x.language) ? t(`viewer.subtitle.lang.${x.language}`) : x.language.toUpperCase()
    const format = x.format.toUpperCase()
    const label = (counts.get(keyOf(x)) ?? 0) > 1 ? t("viewer.subtitle.formatFile", { language, format, file: x.fileName }) : t("viewer.subtitle.format", { language, format })
    // 파일명까지 붙여도 같은 문구(한 파일의 같은 언어 SAMI 클래스 등)면 순번으로 구분한다 — 트랙 id 는 불투명하므로 해석하지 않는다
    const n = (seen.get(label) ?? 0) + 1
    seen.set(label, n)
    return n > 1 ? `${label} (${n})` : label
  })
}

/**
 * ⚙ 메뉴의 "자막" 하위 메뉴 — "자막 파일"(끄기·트랙 라디오)과 "생성된 자막"(표시 체크) 두 그룹.
 * 자막 파일도 생성된 자막도 없거나 찾는 중이면 하위 메뉴를 열 수 없다(값 칸에 "자막 없음").
 * 트리거 값 칸은 지금 표시 중인 자막(파일 트랙 > 생성된 자막 > 꺼짐).
 */
export function SubtitleSubMenu({ ui }: { ui: SubtitleUi }) {
  const { t } = useTranslation()
  const generated = ui.generated
  const labels = trackLabels(ui.tracks, t)
  const none = ui.tracks.length === 0 && !generated?.available
  const current = ui.effectiveId !== null ? labels[ui.tracks.findIndex((x) => x.id === ui.effectiveId)] : undefined
  const value = none
    ? t("viewer.subtitle.none")
    : (current ?? (generated?.shown ? t("viewer.subtitle.generatedLabel", { language: languageText(t, generated.language ?? "") }) : t("viewer.settings.subtitleOff")))
  return (
    <DropdownMenuSub>
      <DropdownMenuSubTrigger disabled={none}>
        <Captions aria-hidden="true" />
        <span className="flex-1 break-keep">{t("viewer.subtitle.button")}</span>{" "}
        <span className="max-w-36 truncate text-xs text-muted-foreground">{value}</span>
      </DropdownMenuSubTrigger>
      <DropdownMenuSubContent className="max-w-80 min-w-44">
        <DropdownMenuLabel className="text-xs text-muted-foreground">{t("viewer.subtitle.fileGroup")}</DropdownMenuLabel>
        {ui.tracks.length === 0 ? (
          <DropdownMenuItem disabled className="break-keep">
            {t("viewer.subtitle.noFile")}
          </DropdownMenuItem>
        ) : (
          <DropdownMenuRadioGroup value={ui.effectiveId ?? OFF} onValueChange={(v) => ui.select(v === OFF ? null : v)}>
            <DropdownMenuRadioItem value={OFF}>{t("viewer.subtitle.off")}</DropdownMenuRadioItem>
            <DropdownMenuSeparator />
            {ui.tracks.map((track, i) => (
              <DropdownMenuRadioItem key={track.id} value={track.id} title={track.fileName} className="break-keep wrap-anywhere">
                {labels[i]}
              </DropdownMenuRadioItem>
            ))}
          </DropdownMenuRadioGroup>
        )}
        <DropdownMenuSeparator />
        <DropdownMenuLabel className="text-xs text-muted-foreground">{t("viewer.subtitle.generatedGroup")}</DropdownMenuLabel>
        {generated?.available ? (
          // 체크 항목을 눌러도 메뉴를 닫지 않는다 — 두 자막을 이어서 조정할 수 있다
          <DropdownMenuCheckboxItem checked={generated.visible} onCheckedChange={generated.toggle} onSelect={(e) => e.preventDefault()} className="break-keep">
            {t("viewer.subtitle.generatedLabel", { language: languageText(t, generated.language ?? "") })}
          </DropdownMenuCheckboxItem>
        ) : (
          <DropdownMenuItem disabled className="break-keep">
            {t("viewer.subtitle.noGenerated")}
          </DropdownMenuItem>
        )}
      </DropdownMenuSubContent>
    </DropdownMenuSub>
  )
}
