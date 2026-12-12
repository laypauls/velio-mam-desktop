import { Ban, History, TriangleAlert, Unplug, type LucideIcon } from "lucide-react"
import type { ReactNode } from "react"
import { useTranslation } from "react-i18next"
import { Button } from "@/components/ui/button"
import { useDisplayName } from "@/hooks/useDisplayName"
import { useRescanFolder } from "@/hooks/useFolderAdmin"
import { useProcessingRetry } from "@/hooks/useJobRetry"
import type { AssetDetail, ProcessingFailureCode } from "@/lib/ipc-contract"
import { useSelectionStore } from "@/stores"

const BANNER_CLASS = "flex flex-col gap-2 rounded-lg border border-border bg-muted/40 p-3 text-sm"
const FAILURE_CODES: readonly ProcessingFailureCode[] = ["tool_missing", "timeout", "unreadable", "corrupt", "too_large", "unsupported", "encode_failed", "other"]

function Banner({ role, icon: Icon, title, body, children }: { role: "status" | "note"; icon: LucideIcon; title: string; body: string; children?: ReactNode }) {
  return (
    <div role={role} className={BANNER_CLASS}>
      <p className="flex items-start gap-2 font-medium break-keep">
        <Icon aria-hidden="true" className="mt-0.5 size-4 shrink-0" />
        {title}
      </p>
      <p className="text-xs break-keep text-muted-foreground">{body}</p>
      {children}
    </div>
  )
}

/** 처리(메타·썸네일·해시) 실패 — 코드만 받아 번역된 사유를 보이고, 되돌릴 수 있을 때만 [다시 시도] 를 둔다. */
function ProcessingFailureBanner({ detail }: { detail: AssetDetail }) {
  const { t } = useTranslation()
  const retry = useProcessingRetry(detail.assetId)
  const retryable = detail.availability === "online" && detail.status === "active"
  return (
    <div role="status" className={BANNER_CLASS}>
      {detail.processingFailures.map((f) => (
        <div key={f.kind} className="flex flex-col gap-0.5">
          <p className="flex items-start gap-2 font-medium break-keep">
            <TriangleAlert aria-hidden="true" className="mt-0.5 size-4 shrink-0" />
            {t(`detail.processingFailure.title.${f.kind}`)}
          </p>
          <p className="pl-6 text-xs break-keep text-muted-foreground">
            {t("detail.processingFailure.reason", { reason: t(`processingError.${FAILURE_CODES.includes(f.code) ? f.code : "other"}`) })}
          </p>
        </div>
      ))}
      {retryable && (
        <Button size="xs" variant="outline" className="self-end" disabled={retry.isPending} onClick={() => retry.mutate()}>
          {t("detail.processingFailure.retry")}
        </Button>
      )}
    </div>
  )
}

/** 사용자가 처리 대기를 삭제한 자산(D9b) — 해제하고 다시 대기열에 올리는 [다시 처리] (`processing_retry_asset`) */
function ProcessingCancelledBanner({ detail }: { detail: AssetDetail }) {
  const { t } = useTranslation()
  const retry = useProcessingRetry(detail.assetId)
  const kinds = detail.processingCancelled.map((k) => t(`status.kind.${k}`)).join(", ")
  return (
    <Banner role="status" icon={Ban} title={t("detail.processingFailure.cancelled.title")} body={t("detail.processingFailure.cancelled.body", { kinds })}>
      {detail.availability === "online" && detail.status === "active" && (
        <Button size="xs" variant="outline" className="self-end" disabled={retry.isPending} onClick={() => retry.mutate()}>
          {t("detail.processingFailure.cancelled.retry")}
        </Button>
      )}
    </Banner>
  )
}

/**
 * 정상(online·active)이면 아무것도 그리지 않는다. 문제 상태(오프라인·파일 없음·이전 버전)만 원인과 대처를 배너로 보여 준다.
 * "이전 버전" 안내(PL6)는 새 버전으로 이동하는 버튼을 포함한다.
 */
export function StatusBanner({ detail }: { detail: AssetDetail }) {
  const { t } = useTranslation()
  const selectOnly = useSelectionStore((s) => s.selectOnly)
  const { nameOf } = useDisplayName()
  const rescan = useRescanFolder()
  const newer = detail.newerVersion
  return (
    <>
      {detail.availability === "offline" && (
        <Banner
          role="status"
          icon={Unplug}
          title={t("detail.banner.offlineTitle")}
          body={detail.volumeLabel ? t("detail.banner.offlineBodyNamed", { volume: detail.volumeLabel }) : t("detail.banner.offlineBody")}
        />
      )}
      {detail.availability === "missing" && (
        <Banner role="status" icon={TriangleAlert} title={t("detail.banner.missingTitle")} body={t("detail.banner.missingBody")}>
          {detail.folderId !== null && (
            <Button size="xs" variant="outline" className="self-start" disabled={rescan.isPending} onClick={() => rescan.mutate(detail.folderId as number)}>
              {t("detail.banner.rescan")}
            </Button>
          )}
        </Banner>
      )}
      {detail.status === "superseded" && (
        <Banner role="note" icon={History} title={t("detail.supersededNotice.title")} body={t("detail.supersededNotice.body")}>
          {newer && (
            <Button size="xs" variant="outline" className="self-start" onClick={() => selectOnly(newer.assetId)}>
              {t("detail.supersededNotice.open", { name: nameOf(newer) })}
            </Button>
          )}
        </Banner>
      )}
      {detail.processingFailures.length > 0 && <ProcessingFailureBanner detail={detail} />}
      {detail.processingCancelled.length > 0 && <ProcessingCancelledBanner detail={detail} />}
    </>
  )
}
