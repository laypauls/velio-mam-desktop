import { Brackets, Film, Gauge, PanelBottom, Settings } from "lucide-react"
import { useTranslation } from "react-i18next"
import { Button } from "@/components/ui/button"
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu"
import { formatNumber } from "@/lib/format"
import { SubtitleSubMenu } from "./SubtitleSubMenu"
import type { ControlsOverlay } from "./useControlsOverlay"
import type { RangeUi } from "./useRangeController"
import type { SceneUi } from "./useSceneController"
import type { SubtitleUi } from "./useSubtitles"
import { PLAYBACK_RATES } from "./viewerMath"

interface Props {
  rate: number
  onRate: (rate: number) => void
  /** 시작 전(포스터) — 메뉴를 열 수 없다 */
  disabled?: boolean
  subtitles?: SubtitleUi
  scene?: SceneUi
  ranges?: RangeUi
  /** 영상일 때만 넘긴다 — "영상 위에 컨트롤 표시" 항목 */
  overlay?: ControlsOverlay
}

/** Radix 체크 항목을 눌러도 메뉴를 닫지 않는다 — 여러 설정을 이어서 바꿀 수 있다 */
const keepOpen = (e: Event) => e.preventDefault()

/**
 * 컨트롤 바의 ⚙ 메뉴 — 자주 쓰지 않는 설정을 모았다: 재생 속도(하위 메뉴) · 자막(하위 메뉴) · 장면전환점 표시 · 구간만 재생 · 영상 위에 컨트롤 표시.
 * 배속이 1× 가 아니면 버튼 위에 배지로 알린다. 항목은 해당 기능이 있을 때만 나온다(음성에는 재생 속도만).
 */
export function PlayerSettingsMenu({ rate, onRate, disabled = false, subtitles, scene, ranges, overlay }: Props) {
  const { t } = useTranslation()
  const rateText = rate === 1 ? t("viewer.settings.rateNormal") : t("viewer.rateOption", { rate })
  const showScene = scene !== undefined && (scene.state === "done" || scene.cuts.length > 0)
  const showRangesOnly = ranges !== undefined && ranges.ranges.length > 0 && ranges.canToggleRangesOnly
  const tail = showScene || showRangesOnly || overlay !== undefined
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button size="icon-sm" variant="ghost" className="relative" disabled={disabled} aria-label={rate === 1 ? t("viewer.settings.button") : t("viewer.settings.buttonRate", { rate })}>
          <Settings aria-hidden="true" />
          {rate !== 1 && (
            <span aria-hidden="true" data-testid="rate-badge" className="pointer-events-none absolute -top-1 -right-1.5 rounded-sm bg-primary px-1 text-[10px] leading-4 font-medium text-primary-foreground tabular-nums">
              {t("viewer.rateOption", { rate })}
            </span>
          )}
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="min-w-56">
        <DropdownMenuSub>
          <DropdownMenuSubTrigger>
            <Gauge aria-hidden="true" />
            <span className="flex-1 break-keep">{t("viewer.rate")}</span>{" "}
            <span className="text-xs text-muted-foreground">{rateText}</span>
          </DropdownMenuSubTrigger>
          <DropdownMenuSubContent>
            <DropdownMenuRadioGroup value={String(rate)} onValueChange={(v) => onRate(Number(v))}>
              {PLAYBACK_RATES.map((r) => (
                <DropdownMenuRadioItem key={r} value={String(r)}>
                  {r === 1 ? t("viewer.settings.rateNormal") : t("viewer.rateOption", { rate: r })}
                </DropdownMenuRadioItem>
              ))}
            </DropdownMenuRadioGroup>
          </DropdownMenuSubContent>
        </DropdownMenuSub>
        {subtitles && <SubtitleSubMenu ui={subtitles} />}
        {tail && <DropdownMenuSeparator />}
        {showScene && scene && (
          <DropdownMenuCheckboxItem checked={scene.visible} onCheckedChange={scene.toggleVisible} onSelect={keepOpen} title={t("scene.toggleHint")} className="break-keep">
            <Film aria-hidden="true" />
            {t("scene.toggleLabel", { count: formatNumber(scene.cuts.length) })}
          </DropdownMenuCheckboxItem>
        )}
        {showRangesOnly && ranges && (
          <DropdownMenuCheckboxItem checked={ranges.rangesOnly} onCheckedChange={ranges.toggleRangesOnly} onSelect={keepOpen} className="break-keep">
            <Brackets aria-hidden="true" />
            {t("ranges.only")}
          </DropdownMenuCheckboxItem>
        )}
        {overlay && (
          <>
            {(showScene || showRangesOnly) && <DropdownMenuSeparator />}
            <DropdownMenuCheckboxItem checked={overlay.enabled} onCheckedChange={overlay.set} onSelect={keepOpen} className="break-keep">
              <PanelBottom aria-hidden="true" />
              {t("settings.player.controlsOverlay")}
            </DropdownMenuCheckboxItem>
          </>
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  )
}
