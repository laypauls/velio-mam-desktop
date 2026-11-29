import { useTranslation } from "react-i18next"
import { aiErrorText } from "@/components/ai/labels"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Progress } from "@/components/ui/progress"
import { formatBytes } from "@/lib/format"
import type { FaceModelStatus } from "@/lib/ipc-contract-faces"

function ModelRow({ model, onRetry, retrying }: { model: FaceModelStatus; onRetry: () => void; retrying: boolean }) {
  const { t } = useTranslation()
  const percent = Math.round((model.progress ?? 0) * 100)
  return (
    <li className="flex flex-col gap-1.5 px-3 py-2">
      <div className="flex items-center gap-2">
        <span className="text-sm font-medium">{model.name}</span>
        <span className="text-xs text-muted-foreground">{formatBytes(model.sizeBytes)}</span>
        <div className="ml-auto flex items-center gap-2">
          <Badge variant={model.state === "failed" ? "destructive" : "outline"} className="rounded-sm">
            {t(`ai.model.state.${model.state}`)}
          </Badge>
          {(model.state === "failed" || model.state === "missing") && (
            <Button size="xs" variant="outline" disabled={retrying} aria-label={t("ai.model.downloadNamed", { name: model.name })} onClick={onRetry}>
              {t("ai.model.download")}
            </Button>
          )}
        </div>
      </div>
      {model.state === "downloading" && (
        <div className="flex items-center gap-2">
          <Progress value={percent} aria-label={t("ai.model.progress", { name: model.name })} />
          <span className="text-xs text-muted-foreground tabular-nums">{percent}%</span>
        </div>
      )}
      {model.state === "failed" && (
        <p role="alert" className="text-xs break-keep text-destructive">
          {model.errorCode === "offline" ? t("ai.model.offline") : aiErrorText(t, model.errorCode ?? "unknown")}
        </p>
      )}
    </li>
  )
}

/** 얼굴 모델(검출·인식) 준비 상태 — 크기·상태·다운로드 진행률·실패 사유. 다시 받기는 `faces_retry_failed` 가 모델 다운로드도 다시 시작한다 */
export function FacesModels({ models, onRetry, retrying }: { models: FaceModelStatus[]; onRetry: () => void; retrying: boolean }) {
  const { t } = useTranslation()
  return (
    <ul aria-label={t("faces.settings.models")} className="flex flex-col divide-y divide-border rounded-lg border border-border">
      {models.map((m) => (
        <ModelRow key={m.modelId} model={m} onRetry={onRetry} retrying={retrying} />
      ))}
    </ul>
  )
}
