import { useState } from "react"
import { useTranslation } from "react-i18next"
import { formatDuration } from "@/lib/format"
import { SceneNav } from "./SceneControls"
import type { SceneUi } from "./useSceneController"

interface Props {
  currentSec: number
  totalSec: number
  /** 있고 컷이 있으면 `장면 N` 과 이전/다음 장면 버튼을 함께 보인다 */
  scene?: SceneUi
}

/**
 * 시간 알약 — `현재 / 전체 · [‹] 장면 N [›]`. 시간을 누르면 경과(`13:32`)와 남은 시간(`-26:54`)을 바꿔 보인다.
 * 접근성 이름은 현재 표시 방식에 맞춘다(`현재 / 전체` 또는 `남은 시간 / 전체`).
 */
export function TimePill({ currentSec, totalSec, scene }: Props) {
  const { t } = useTranslation()
  const [remaining, setRemaining] = useState(false)
  const total = formatDuration(totalSec * 1000)
  const current = formatDuration(currentSec * 1000)
  const leftSec = Math.max(totalSec - currentSec, 0)
  const left = formatDuration(leftSec * 1000)
  return (
    <div className="flex items-center gap-1 rounded-full bg-muted/60 px-2 py-0.5">
      <button
        type="button"
        aria-label={remaining ? t("viewer.positionRemaining", { remaining: left, total }) : t("viewer.position", { current, total })}
        title={t("viewer.timeToggle")}
        onClick={() => setRemaining((v) => !v)}
        className="rounded-sm text-xs text-muted-foreground tabular-nums outline-none focus-visible:ring-2 focus-visible:ring-ring"
      >
        {remaining ? (leftSec > 0 ? `-${left}` : left) : current} / {total}
      </button>
      {scene && <SceneNav ui={scene} currentMs={currentSec * 1000} />}
    </div>
  )
}
