import { useId, useState } from "react"
import { useTranslation } from "react-i18next"
import { Slider } from "@/components/ui/slider"
import { errorKey } from "@/lib/errors"
import { GROUP_THRESHOLD_MAX, GROUP_THRESHOLD_MIN, GROUP_THRESHOLD_STEP, type FacesStatus } from "@/lib/ipc-contract-faces"
import { SettingsSubsection } from "../SettingsSubsection"
import { useFacesSettings } from "./useFacesSettings"

const round2 = (n: number) => Math.round(n * 100) / 100

/**
 * 자동 묶기 기준 슬라이더 — 끄는 동안(드래그)은 화면 값만 바꾸고 손을 뗄 때(`onValueCommit`) 한 번 저장한다.
 * 저장이 실패하면 서버 값으로 되돌리고 인라인 오류를 보인다. 얼굴 인식이 꺼져 있으면 비활성. 바꾼 값은 앞으로 묶는 얼굴에만 적용된다.
 */
export function FacesThresholdRow({ status }: { status: FacesStatus }) {
  const { t } = useTranslation()
  const { setThreshold } = useFacesSettings()
  // 드래그 중 화면 값. base 가 저장된 값과 다르면(저장 성공 후 등) 오래된 값이므로 무시한다
  const [draft, setDraft] = useState<{ base: number; value: number } | null>(null)
  const errorId = useId()
  const value = draft && draft.base === status.groupThreshold ? draft.value : status.groupThreshold

  const commit = (next: number) => {
    const v = round2(next)
    if (v === status.groupThreshold) return setDraft(null)
    setThreshold.mutate(v, { onSettled: () => setDraft(null) })
  }

  return (
    <SettingsSubsection title={t("faces.settings.groupTitle")}>
      <div className="flex flex-col gap-2">
        <div className="flex items-center justify-between gap-4">
          <span className="text-sm font-medium">{t("faces.settings.thresholdLabel")}</span>
          <span className="text-sm font-medium tabular-nums" aria-hidden="true">
            {value.toFixed(2)}
          </span>
        </div>
        <Slider
          aria-label={t("faces.settings.thresholdLabel")}
          aria-describedby={setThreshold.isError ? errorId : undefined}
          min={GROUP_THRESHOLD_MIN}
          max={GROUP_THRESHOLD_MAX}
          step={GROUP_THRESHOLD_STEP}
          value={[value]}
          disabled={!status.enabled}
          onValueChange={([v]) => setDraft({ base: status.groupThreshold, value: round2(v) })}
          onValueCommit={([v]) => commit(v)}
        />
        <div className="flex justify-between text-xs text-muted-foreground">
          <span>{t("faces.settings.thresholdLoose")}</span>
          <span>{t("faces.settings.thresholdStrict")}</span>
        </div>
        <p className="text-xs break-keep text-muted-foreground">{t("faces.settings.thresholdHint")}</p>
        <p className="text-xs break-keep text-muted-foreground">{t("faces.settings.thresholdScope")}</p>
        {setThreshold.isError && (
          <p id={errorId} role="alert" className="text-xs break-keep text-destructive">
            {t(errorKey(setThreshold.error))}
          </p>
        )}
      </div>
    </SettingsSubsection>
  )
}
