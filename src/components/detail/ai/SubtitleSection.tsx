import { Play } from "lucide-react"
import { useState } from "react"
import { useTranslation } from "react-i18next"
import { languageText } from "@/components/ai/labels"
import { Button } from "@/components/ui/button"
import { formatDuration } from "@/lib/format"
import type { AnalysisStatus, Subtitle } from "@/lib/ipc-contract-ai"
import { useViewStore } from "@/stores"
import { SubtitleExportMenu } from "@/components/subtitle/SubtitleExportMenu"
import { SubtitlePanel } from "@/components/subtitle/SubtitlePanel"
import { SubtitleDeleteButton } from "./SubtitleDeleteButton"
import { SubtitleGenerateButton } from "./SubtitleGenerateButton"
import { SubtitleSkipNotice } from "./SubtitleSkipNotice"

/** 처음에는 앞 3구간만 보여 주고, "전체 보기" 를 누르면 자막 패널(전체 문장·찾기·내보내기)이 열린다 */
const PREVIEW = 3

/** D4: 자막(감지 언어 표시)과 구간 목록. 구간을 누르면 큰 보기 플레이어가 그 시각으로 이동한다. 생성·다시 생성 버튼을 함께 둔다. */
export function SubtitleSection({ assetId, subtitle, busy = false, status }: { assetId: number; subtitle: Subtitle | null; busy?: boolean; status?: AnalysisStatus }) {
  const { t } = useTranslation()
  const seek = useViewStore((s) => s.seekPreview)
  const [panelOpen, setPanelOpen] = useState(false)

  if (!subtitle) {
    return (
      <section className="flex flex-col items-start gap-1">
        <h3 className="text-xs font-medium text-muted-foreground">{t("ai.subtitle.title")}</h3>
        <p className="text-sm text-muted-foreground">{t("ai.subtitle.none")}</p>
        <SubtitleSkipNotice assetId={assetId} status={status} />
        <SubtitleGenerateButton assetId={assetId} hasSubtitle={false} busy={busy} />
      </section>
    )
  }
  const segments = subtitle.segments.slice(0, PREVIEW)
  if (panelOpen) {
    return (
      <section className="flex h-128 max-h-[70vh] flex-col gap-2">
        <div className="flex items-center justify-between gap-2">
          <h3 className="text-xs font-medium text-muted-foreground">{t("ai.subtitle.panel.title")}</h3>
          <Button size="xs" variant="ghost" onClick={() => setPanelOpen(false)}>
            {t("ai.subtitle.panel.close")}
          </Button>
        </div>
        <SubtitlePanel assetId={assetId} />
      </section>
    )
  }
  return (
    <section className="flex flex-col gap-1">
      <div className="flex items-center justify-between gap-2">
        <h3 className="text-xs font-medium text-muted-foreground">
          {t("ai.subtitle.titleLang", { lang: languageText(t, subtitle.language) })}
        </h3>
        <div className="flex items-center gap-1">
          <SubtitleExportMenu assetId={assetId} language={subtitle.language} />
          <SubtitleGenerateButton assetId={assetId} hasSubtitle busy={busy} />
          <SubtitleDeleteButton assetId={assetId} segmentCount={subtitle.segments.length} busy={busy} />
        </div>
      </div>
      <SubtitleSkipNotice assetId={assetId} status={status} />
      <ul aria-label={t("ai.subtitle.segments")} className="flex flex-col">
        {segments.map((s) => (
          <li key={s.startMs}>
            <button
              type="button"
              aria-label={t("ai.subtitle.seek", {
                time: formatDuration(s.startMs),
                text: s.text,
              })}
              onClick={() => seek(assetId, s.startMs)}
              className="flex w-full items-start gap-2 rounded-md px-1 py-1 text-left text-sm hover:bg-muted"
            >
              <span className="shrink-0 text-xs text-muted-foreground tabular-nums">{formatDuration(s.startMs)}</span>
              <span className="min-w-0 flex-1 break-words select-text">{s.text}</span>
              <Play aria-hidden="true" className="mt-0.5 size-3.5 shrink-0 text-muted-foreground" />
            </button>
          </li>
        ))}
      </ul>
      {subtitle.segments.length > PREVIEW && (
        <Button size="xs" variant="ghost" className="self-start" onClick={() => setPanelOpen(true)}>
          {t("ai.subtitle.showAll", { count: subtitle.segments.length })}
        </Button>
      )}
    </section>
  )
}
