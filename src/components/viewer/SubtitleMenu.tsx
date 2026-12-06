import { Captions } from "lucide-react"
import { useEffect, useRef } from "react"
import { useTranslation } from "react-i18next"
import { Button } from "@/components/ui/button"
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "@/components/ui/tooltip"
import type { SubtitleUi } from "./useSubtitles"

/** 직전에 켜져 있던 자막 — 켜기 버튼이 되돌릴 대상 */
interface LastOn {
  trackId: string | null
  generated: boolean
}

/**
 * 컨트롤 바의 자막 버튼(CC) — 클릭 = 자막 켜기/끄기(트랙 선택은 ⚙ 메뉴 › 자막). 버튼이 눌린 상태 = 파일 트랙이나 생성된 자막이 표시 중.
 * 끄면 두 자막을 모두 끄고, 다시 켜면 직전에 켜져 있던 것(파일 트랙·생성된 자막)을 복원한다. 켠 적이 없으면 선택된/첫 트랙, 트랙이 없으면 생성된 자막.
 * 자막 파일도 생성된 자막도 없거나 찾는 중이면 비활성 + "자막 없음" 툴팁.
 */
export function SubtitleMenu({ ui }: { ui: SubtitleUi }) {
  const { t } = useTranslation()
  const label = t("viewer.subtitle.button")
  const generated = ui.generated
  const on = ui.effectiveId !== null || generated?.shown === true
  const shown = generated?.shown === true
  const last = useRef<LastOn>({ trackId: null, generated: false })
  useEffect(() => {
    if (on) last.current = { trackId: ui.effectiveId, generated: shown }
  }, [on, ui.effectiveId, shown])

  if (ui.tracks.length === 0 && !generated?.available) {
    // 비활성 버튼은 포인터 이벤트를 받지 못해 툴팁이 뜨지 않는다 — span 으로 감싼다
    return (
      <TooltipProvider>
        <Tooltip>
          <TooltipTrigger asChild>
            <span className="inline-flex">
              <Button size="icon-sm" variant="ghost" aria-label={label} aria-pressed={false} disabled>
                <Captions aria-hidden="true" />
              </Button>
            </span>
          </TooltipTrigger>
          <TooltipContent className="break-keep">{t("viewer.subtitle.none")}</TooltipContent>
        </Tooltip>
      </TooltipProvider>
    )
  }

  const toggle = () => {
    if (on) {
      if (ui.effectiveId !== null) ui.select(null)
      if (shown) generated?.toggle()
      return
    }
    const prev = last.current
    let trackId = prev.trackId !== null && ui.tracks.some((x) => x.id === prev.trackId) ? prev.trackId : null
    let wantGenerated = prev.generated
    if (trackId === null && !wantGenerated) {
      const remembered = ui.selectedId !== null && ui.tracks.some((x) => x.id === ui.selectedId) ? ui.selectedId : null
      trackId = remembered ?? ui.tracks[0]?.id ?? null
      wantGenerated = trackId === null
    }
    if (trackId !== null) ui.select(trackId)
    if (wantGenerated && generated?.available && !generated.visible) generated.toggle()
  }
  return (
    <Button size="icon-sm" variant={on ? "secondary" : "ghost"} aria-label={label} aria-pressed={on} title={t("viewer.subtitle.toggleHint")} onClick={toggle}>
      <Captions aria-hidden="true" />
    </Button>
  )
}
