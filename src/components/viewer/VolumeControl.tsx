import { Volume2, VolumeX } from "lucide-react"
import { useTranslation } from "react-i18next"
import { Button } from "@/components/ui/button"
import { Slider } from "@/components/ui/slider"

interface Props {
  volume: number
  muted: boolean
  disabled?: boolean
  onVolume: (volume: number) => void
  onToggleMute: () => void
  /** 휠 처리용 요소 참조(콜백 ref) — 스테이지 휠과 같은 누적기를 쓴다 */
  boxRef: (el: HTMLDivElement | null) => void
}

/**
 * 음량 — 아이콘(음소거)만 두고 hover·포커스 시 슬라이더가 펼쳐진다. 슬라이더는 접힌 동안에도 DOM 에 있어 키보드·보조 기술로 쓸 수 있고,
 * 휠 조절(아이콘·슬라이더 위)은 접힌 상태에서도 아이콘 위에서 동작한다.
 */
export function VolumeControl({ volume, muted, disabled, onVolume, onToggleMute, boxRef }: Props) {
  const { t } = useTranslation()
  const shown = muted ? 0 : volume
  return (
    <div ref={boxRef} className="group/vol flex items-center">
      <Button size="icon-sm" variant="ghost" aria-label={muted ? t("viewer.unmute") : t("viewer.mute")} aria-pressed={muted} disabled={disabled} onClick={onToggleMute}>
        {muted || volume === 0 ? <VolumeX aria-hidden="true" /> : <Volume2 aria-hidden="true" />}
      </Button>
      <div className="w-0 overflow-hidden px-0 py-2.5 opacity-0 transition-[width,opacity,padding] group-focus-within/vol:w-24 group-focus-within/vol:px-1.5 group-focus-within/vol:opacity-100 group-hover/vol:w-24 group-hover/vol:px-1.5 group-hover/vol:opacity-100">
        {/* 공용 슬라이더의 thumb 은 bg-background 라 채워진 range(bg-primary) 위에서 테두리가 묻혀 구멍처럼 보인다 — 이 컨트롤에서만 채운 원판으로 덮어쓴다 */}
        <Slider aria-label={t("viewer.volume")} disabled={disabled} className="w-full [&_[data-slot=slider-thumb]]:bg-primary"min={0} max={1} step={0.05} value={[shown]} onValueChange={([v]) => onVolume(v)} />
      </div>
    </div>
  )
}
