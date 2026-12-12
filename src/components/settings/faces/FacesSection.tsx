import { Pause, Play } from "lucide-react"
import { useId, useState } from "react"
import { useTranslation } from "react-i18next"
import { Button } from "@/components/ui/button"
import { Progress } from "@/components/ui/progress"
import { Skeleton } from "@/components/ui/skeleton"
import { Switch } from "@/components/ui/switch"
import { useFacesStatus } from "@/hooks/useFaces"
import { useSettingsDefaults } from "@/hooks/useSettings"
import { errorKey } from "@/lib/errors"
import { formatNumber } from "@/lib/format"
import type { FacesStatus } from "@/lib/ipc-contract-faces"
import { anyChanged } from "../advancedChanged"
import { SettingRow } from "../SettingRow"
import { SettingsAdvanced } from "../SettingsAdvanced"
import { SubsectionHeading } from "../SettingsSubsection"
import { FacesDeleteAll } from "./FacesDeleteAll"
import { FacesDisableDialog } from "./FacesDisableDialog"
import { FacesNoticeDialog } from "./FacesNoticeDialog"
import { FacesThresholdRow } from "./FacesThresholdRow"
import { useFacesSettings } from "./useFacesSettings"

/** 처리 진행 — 완료 / 전체, 일시정지·재개, 실패 다시 시도, 건너뜀 안내 */
function FacesProgress({ status }: { status: FacesStatus }) {
  const { t } = useTranslation()
  const { togglePause, retry } = useFacesSettings()
  const { done, queued, failed, skipped, faces, persons } = status.counts
  const total = done + queued + failed + skipped
  const percent = total === 0 ? 0 : Math.round((done / total) * 100)
  return (
    <div className="flex flex-col gap-2">
      <div className="flex items-center gap-2">
        <Progress value={percent} aria-label={t("faces.settings.progress")} />
        <span className="shrink-0 text-xs text-muted-foreground tabular-nums">
          {formatNumber(done)} / {formatNumber(total)}
        </span>
        <Button size="xs" variant="outline" disabled={togglePause.isPending} onClick={() => togglePause.mutate(status.paused)}>
          {status.paused ? <Play aria-hidden="true" /> : <Pause aria-hidden="true" />}
          {t(status.paused ? "faces.settings.resume" : "faces.settings.pause")}
        </Button>
      </div>
      <p className="text-xs break-keep text-muted-foreground">{t("faces.settings.totals", { faces: formatNumber(faces), persons: formatNumber(persons) })}</p>
      {skipped > 0 && <p className="text-xs break-keep text-muted-foreground">{t("faces.settings.skipped", { count: formatNumber(skipped) })}</p>}
      {failed > 0 && (
        <div className="flex items-center gap-2">
          <span className="text-xs break-keep text-destructive">{t("faces.settings.failed", { count: formatNumber(failed) })}</span>
          <Button size="xs" variant="outline" disabled={retry.isPending} onClick={() => retry.mutate()}>
            {t("faces.settings.retry")}
          </Button>
        </div>
      )}
      {(togglePause.isError || retry.isError) && (
        <p role="alert" className="text-xs break-keep text-destructive">
          {t(errorKey(togglePause.error ?? retry.error))}
        </p>
      )}
    </div>
  )
}

/**
 * 설정 > 로컬 AI·검색 > 얼굴 인식·인물 묶기 — 기본 꺼짐. 모델 상태는 "로컬 모델" 섹션(`LocalModelsSection`), 자동 묶기 기준은 고급 설정. 처음 켜면 안내(D7)를 거치고, 끌 때는 "인물 데이터도 삭제" 를 고를 수 있다.
 * 로컬에서만 처리하며 외부 AI 동의와 무관하다.
 */
export function FacesSection() {
  const { t } = useTranslation()
  const status = useFacesStatus()
  const { enable, disable } = useFacesSettings()
  const defaults = useSettingsDefaults().data
  const headingId = useId()
  const [noticeOpen, setNoticeOpen] = useState(false)
  const [disableOpen, setDisableOpen] = useState(false)
  const s = status.data

  const startEnable = () => {
    enable.reset()
    if (s && !s.noticeAccepted) setNoticeOpen(true)
    else enable.mutate(false)
  }

  return (
    <section aria-labelledby={headingId} className="flex flex-col gap-3">
      <SubsectionHeading id={headingId} title={t("faces.settings.section")} />
      <SettingRow label={t("faces.settings.title")} description={t("faces.settings.hint")}>
        <Switch
          aria-label={t("faces.settings.title")}
          checked={s?.enabled ?? false}
          disabled={!s || enable.isPending || disable.isPending}
          onCheckedChange={(on) => (on ? startEnable() : setDisableOpen(true))}
        />
      </SettingRow>
      {status.isPending && <Skeleton role="status" aria-busy="true" aria-label={t("common.loading")} className="h-16 w-full" />}
      {status.isError && (
        <p role="alert" className="text-xs break-keep text-destructive">
          {t(errorKey(status.error))}
        </p>
      )}
      {!noticeOpen && enable.isError && (
        <p role="alert" className="text-xs break-keep text-destructive">
          {t(errorKey(enable.error))}
        </p>
      )}
      {s?.enabled && (
        <FacesProgress status={s} />
      )}
      {s && !s.enabled && s.counts.faces > 0 && (
        <p className="text-xs break-keep text-muted-foreground">{t("faces.settings.keptData", { faces: formatNumber(s.counts.faces), persons: formatNumber(s.counts.persons) })}</p>
      )}
      <FacesDeleteAll />
      {s && (
        <SettingsAdvanced names={[t("faces.settings.thresholdLabel")]} changed={anyChanged([[s.groupThreshold, defaults?.facesGroupThreshold]])}>
          <FacesThresholdRow status={s} />
        </SettingsAdvanced>
      )}
      <FacesNoticeDialog
        open={noticeOpen}
        modelBytes={(s?.detector.sizeBytes ?? 0) + (s?.embedder.sizeBytes ?? 0)}
        pending={enable.isPending}
        error={enable.error}
        onCancel={() => {
          enable.reset()
          setNoticeOpen(false)
        }}
        onConfirm={() => enable.mutate(true, { onSuccess: () => setNoticeOpen(false) })}
      />
      <FacesDisableDialog
        key={String(disableOpen)}
        open={disableOpen}
        pending={disable.isPending}
        error={disable.error}
        onCancel={() => {
          disable.reset()
          setDisableOpen(false)
        }}
        onConfirm={(deleteData) => disable.mutate(deleteData, { onSuccess: () => setDisableOpen(false) })}
      />
    </section>
  )
}
