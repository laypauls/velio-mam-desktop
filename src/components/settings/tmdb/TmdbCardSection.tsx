import { CircleAlert, Database, Info, Loader2, RotateCcw, ShieldCheck, Trash2 } from "lucide-react"
import { useState, type ReactNode } from "react"
import { useTranslation } from "react-i18next"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { useTmdbClearCache, useTmdbRetryFailed, useTmdbSetConsent, useTmdbStatus } from "@/hooks/useTmdb"
import { tmdbErrorKey } from "@/lib/errors-tmdb"
import { formatBytes, formatDate, formatDateTime, formatNumber } from "@/lib/format"
import type { PluginInfo } from "@/lib/ipc-plugin"
import type { TmdbStatus } from "@/lib/ipc-tmdb"
import { TmdbAttribution } from "./TmdbAttribution"
import { TmdbConsentDialog } from "./TmdbConsentDialog"
import { TmdbKeyCheck } from "./TmdbKeyCheck"

function Row({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs">
      <span className="w-14 shrink-0 font-medium">{label}</span>
      {children}
    </div>
  )
}

/** 키 상태 한 줄 — 설정 파일의 비밀 항목이라 값은 오지 않는다(상태 종류만). 문제가 있으면 `role="alert"` */
function KeyRow({ status, pluginId }: { status: TmdbStatus; pluginId: string }) {
  const { t } = useTranslation()
  const bad = status.key !== "set"
  return (
    <Row label={t("tmdb.key.label")}>
      {bad ? (
        <p role="alert" className="flex items-start gap-1 break-keep text-destructive">
          <CircleAlert aria-hidden="true" className="mt-0.5 size-3.5 shrink-0" />
          {t(`tmdb.key.${status.key}`)}
        </p>
      ) : (
        <span>{t("tmdb.key.set")}</span>
      )}
      <TmdbKeyCheck pluginId={pluginId} consentGiven={status.consent.given} />
    </Row>
  )
}

function networkText(t: ReturnType<typeof useTranslation>["t"], s: TmdbStatus): string {
  if (s.network === "rateLimited") {
    return s.rateLimitedUntil === null ? t("tmdb.network.rateLimitedNoTime") : t("tmdb.network.rateLimited", { until: formatDateTime(s.rateLimitedUntil) })
  }
  return t(`tmdb.network.${s.network}`)
}

function StatusBody({ plugin, status }: { plugin: PluginInfo; status: TmdbStatus }) {
  const { t } = useTranslation()
  const setConsent = useTmdbSetConsent(plugin.id)
  const retry = useTmdbRetryFailed(plugin.id)
  const clear = useTmdbClearCache(plugin.id)
  const [mode, setMode] = useState<"give" | "withdraw">("give")
  const [open, setOpen] = useState(false)
  const openDialog = (m: "give" | "withdraw") => {
    setMode(m)
    setOpen(true)
  }
  const { counts, cache } = status
  const waiting = counts.queued + counts.deferred
  const actionError = [retry, clear].find((m) => m.isError)?.error ?? null
  return (
    <>
      <Row label={t("tmdb.consent.label")}>
        {status.consent.given ? (
          <>
            <span className="flex items-center gap-1">
              <ShieldCheck aria-hidden="true" className="size-3.5 shrink-0" />
              {t("tmdb.consent.given", { date: status.consent.at === null ? "" : formatDate(status.consent.at) })}
            </span>
            <Button size="xs" variant="outline" onClick={() => openDialog("withdraw")}>
              {t("tmdb.consent.withdraw")}
            </Button>
          </>
        ) : (
          <>
            <span className="break-keep text-muted-foreground">{t("tmdb.consent.notGiven")}</span>
            <Button size="xs" variant="outline" onClick={() => openDialog("give")}>
              {t("tmdb.consent.give")}
            </Button>
          </>
        )}
      </Row>
      <KeyRow status={status} pluginId={plugin.id} />
      <Row label={t("tmdb.network.label")}>
        <span role="status">{networkText(t, status)}</span>
      </Row>
      {status.budgetExceeded && (
        <p role="status" className="flex items-start gap-1 text-xs break-keep text-muted-foreground">
          <Info aria-hidden="true" className="mt-0.5 size-3.5 shrink-0" />
          {t("tmdb.budgetExceeded")}
        </p>
      )}
      <Row label={t("tmdb.counts.label")}>
        <span className="break-keep">
          {t("tmdb.counts.summary", { linked: formatNumber(counts.linked), review: formatNumber(counts.review), unlinked: formatNumber(counts.unlinked) })}
        </span>
      </Row>
      <Row label="">
        <span>{t("tmdb.counts.queue", { waiting: formatNumber(waiting), outOfScope: formatNumber(counts.outOfScope), failed: formatNumber(counts.failed) })}</span>
        {counts.failed > 0 && (
          <Button size="xs" variant="outline" disabled={retry.isPending} onClick={() => retry.mutate()}>
            {retry.isPending ? <Loader2 aria-hidden="true" className="animate-spin" /> : <RotateCcw aria-hidden="true" />}
            {t("tmdb.counts.retry")}
          </Button>
        )}
      </Row>
      <Row label={t("tmdb.cache.label")}>
        <span className="flex items-center gap-1">
          <Database aria-hidden="true" className="size-3.5 shrink-0" />
          {t("tmdb.cache.summary", { entries: formatNumber(cache.entries), images: formatNumber(cache.images), size: formatBytes(cache.imageBytes) })}
        </span>
        <Button
          size="xs"
          variant="outline"
          disabled={clear.isPending}
          onClick={() =>
            clear.mutate(undefined, {
              onSuccess: (r) => toast.success(t("tmdb.cache.cleared", { entries: formatNumber(r.deletedEntries), images: formatNumber(r.deletedImages) })),
            })
          }
        >
          {clear.isPending ? <Loader2 aria-hidden="true" className="animate-spin" /> : <Trash2 aria-hidden="true" />}
          {t("tmdb.cache.clear")}
        </Button>
      </Row>
      {actionError !== null && (
        <p role="alert" className="text-xs break-keep text-destructive">
          {t(tmdbErrorKey(actionError))}
        </p>
      )}
      <TmdbConsentDialog
        mode={mode}
        open={open}
        pluginName={plugin.displayName}
        pending={setConsent.isPending}
        error={setConsent.isError ? setConsent.error : null}
        onConfirm={() => setConsent.mutate(mode === "give", { onSuccess: () => setOpen(false) })}
        onCancel={() => {
          setConsent.reset()
          setOpen(false)
        }}
      />
    </>
  )
}

/**
 * `meta.tmdb` 를 선언한 플러그인 카드 안의 TMDB 영역 — 전송 항목·동의·키·네트워크·집계·캐시와 이용 고지.
 * 동의는 켜기와 분리 — 이 영역에서만 받는다(동의하면 호스트가 `meta.tmdb` 를 허용). 상태는 `tmdb://changed`·창 포커스로 다시 받는다.
 */
export function TmdbCardSection({ plugin }: { plugin: PluginInfo }) {
  const { t } = useTranslation()
  const status = useTmdbStatus(plugin.id, true)
  return (
    <section aria-label={t("tmdb.card.section")} className="flex flex-col gap-1.5 rounded-lg border border-border p-3">
      <p className="text-xs break-keep">{t("tmdb.card.sends")}</p>
      <p className="text-xs break-keep">{t("tmdb.card.notSends")}</p>
      <p className="flex items-start gap-1 text-xs break-keep text-muted-foreground">
        <Info aria-hidden="true" className="mt-0.5 size-3.5 shrink-0" />
        {t("tmdb.card.scope")}
      </p>
      {status.data ? (
        <StatusBody plugin={plugin} status={status.data} />
      ) : status.isError ? (
        <p role="alert" className="text-xs break-keep text-destructive">
          {t("tmdb.statusLoadError")}
        </p>
      ) : (
        <p role="status" className="text-xs text-muted-foreground">
          {t("common.loading")}
        </p>
      )}
      <TmdbAttribution />
    </section>
  )
}
