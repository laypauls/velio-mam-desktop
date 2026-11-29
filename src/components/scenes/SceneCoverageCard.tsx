import { useQueryClient } from "@tanstack/react-query"
import { MessageSquareText } from "lucide-react"
import { useState } from "react"
import { useTranslation } from "react-i18next"
import { toast } from "sonner"
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog"
import { Button } from "@/components/ui/button"
import { Progress } from "@/components/ui/progress"
import { qk } from "@/hooks/keys"
import { useMomentCoverage } from "@/hooks/useMoments"
import { useSubtitleActions } from "@/hooks/useSubtitleActions"
import { useApi } from "@/lib/api"
import { errorKey } from "@/lib/errors"
import { formatNumber } from "@/lib/format"
import type { MomentCoverage } from "@/lib/ipc-contract-moments"

/** 자막 없는 동영상·음성을 모두 대기열에 올린다 — 확인 뒤 기존 일괄 생성(`generate_subtitles_all`)을 그대로 호출한다. */
export function SubtitleBatchButton({ variant = "outline" }: { variant?: "outline" | "default" }) {
  const { t } = useTranslation()
  const api = useApi()
  const qc = useQueryClient()
  const { block, reasonText } = useSubtitleActions()
  const [open, setOpen] = useState(false)
  const [busy, setBusy] = useState(false)

  const run = async () => {
    setBusy(true)
    try {
      const { queued } = await api.generateSubtitlesAll()
      if (queued > 0) toast.success(t("ai.subtitle.queued", { queued: formatNumber(queued) }))
      else toast.info(t("ai.subtitle.nothingQueued"))
      void qc.invalidateQueries({ queryKey: qk.assetAiAll })
    } catch (e) {
      toast.error(t(errorKey(e)))
    } finally {
      setBusy(false)
    }
  }

  return (
    <>
      <Button size="sm" variant={variant} disabled={block !== null || busy} title={reasonText ?? undefined} onClick={() => setOpen(true)}>
        <MessageSquareText aria-hidden="true" />
        {t("scenes.coverage.generate")}
      </Button>
      <AlertDialog open={open} onOpenChange={setOpen}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t("ai.local.subtitleBatchConfirmTitle")}</AlertDialogTitle>
            <AlertDialogDescription className="break-keep">
              {t("ai.local.subtitleBatchConfirmDescription")}
              <span className="mt-2 block">{t("scenes.coverage.confirmScope")}</span>
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t("common.cancel")}</AlertDialogCancel>
            <AlertDialogAction onClick={() => void run()}>{t("ai.local.subtitleBatchStart")}</AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  )
}

/** 검색 가능 범위 — "자막 있음 N / 전체 M개" 막대. 자막이 없는 파일은 검색되지 않는다는 안내와 일괄 생성 진입점. */
export function SceneCoverageCard({ coverage }: { coverage?: MomentCoverage }) {
  const { t } = useTranslation()
  const q = useMomentCoverage()
  const data = coverage ?? q.data
  if (!data) return null
  const missing = Math.max(0, data.total - data.subtitled)
  const percent = data.total === 0 ? 0 : Math.round((data.subtitled / data.total) * 100)
  return (
    <section aria-label={t("scenes.coverage.title")} className="flex flex-col gap-2 rounded-lg border border-border bg-card p-3 text-sm">
      <h3 className="text-xs font-semibold text-muted-foreground">{t("scenes.coverage.title")}</h3>
      <Progress value={percent} aria-label={t("scenes.coverage.title")} />
      <p className="break-keep">{t("scenes.coverage.value", { subtitled: formatNumber(data.subtitled), total: formatNumber(data.total), missing: formatNumber(missing) })}</p>
      {missing > 0 && <SubtitleBatchButton />}
    </section>
  )
}
