import { Pause, Play, SkipBack, SkipForward, SquareChevronLeft, SquareChevronRight } from "lucide-react"
import { useTranslation } from "react-i18next"
import { Button } from "@/components/ui/button"
import { useHoldRepeat } from "./useHoldRepeat"

/** 이전/다음 콘텐츠 이동 — 연속 재생은 대기열, 단독 보기는 갤러리의 현재 결과 순서. 처음/끝에서는 숨기지 않고 비활성화한다 */
export interface ContentNav {
  canPrev: boolean
  canNext: boolean
  onPrev: () => void
  onNext: () => void
}

interface Props {
  paused: boolean
  /** 없으면 이전/다음 콘텐츠 버튼을 그리지 않는다 */
  nav?: ContentNav
  onTogglePlay: () => void
}

/** 프레임 이동 버튼 — 누르고 있으면 반복한다 (`useHoldRepeat`) */
function FrameStepButton({ dir, label, title, disabled, onStep }: { dir: 1 | -1; label: string; title: string; disabled?: boolean; onStep: (dir: 1 | -1) => void | Promise<unknown> }) {
  const hold = useHoldRepeat(() => onStep(dir))
  return (
    <Button size="icon-sm" variant="ghost" aria-label={label} title={title} disabled={disabled} {...hold}>
      {dir < 0 ? <SquareChevronLeft aria-hidden="true" /> : <SquareChevronRight aria-hidden="true" />}
    </Button>
  )
}

/** 재생 그룹 — `[이전 콘텐츠] (재생) [다음 콘텐츠]` */
export function PlayControls({ paused, nav, onTogglePlay }: Props) {
  const { t } = useTranslation()
  const tip = (label: string, key: string) => t("viewer.withKey", { label, key })
  return (
    <div className="flex items-center gap-1">
      {nav && (
        <Button size="icon-sm" variant="ghost" aria-label={t("viewer.contentPrev")} title={tip(t("viewer.contentPrev"), "Shift+P")} disabled={!nav.canPrev} onClick={nav.onPrev}>
          <SkipBack aria-hidden="true" />
        </Button>
      )}
      <Button
        size="icon"
        variant="default"
        className="rounded-full"
        aria-label={paused ? t("viewer.play") : t("viewer.pause")}
        title={tip(paused ? t("viewer.play") : t("viewer.pause"), "Space")}
        onClick={onTogglePlay}
      >
        {paused ? <Play aria-hidden="true" /> : <Pause aria-hidden="true" />}
      </Button>
      {nav && (
        <Button size="icon-sm" variant="ghost" aria-label={t("viewer.contentNext")} title={tip(t("viewer.contentNext"), "Shift+N")} disabled={!nav.canNext} onClick={nav.onNext}>
          <SkipForward aria-hidden="true" />
        </Button>
      )}
    </div>
  )
}

/** 프레임 이동 그룹 `[‹] [›]` (영상만) — 정지 중 1프레임, 재생 중 설정한 초. 시간 알약 옆에 둔다 */
export function FrameStepControls({ disabled, onStep }: { disabled?: boolean; onStep: (dir: 1 | -1) => void | Promise<unknown> }) {
  const { t } = useTranslation()
  const tip = (label: string, key: string) => t("viewer.withKey", { label, key })
  return (
    <div className="flex items-center">
      <FrameStepButton dir={-1} label={t("viewer.framePrev")} title={tip(t("viewer.framePrev"), ",")} disabled={disabled} onStep={onStep} />
      <FrameStepButton dir={1} label={t("viewer.frameNext")} title={tip(t("viewer.frameNext"), ".")} disabled={disabled} onStep={onStep} />
    </div>
  )
}
