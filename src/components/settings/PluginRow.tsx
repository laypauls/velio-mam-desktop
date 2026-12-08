import { Play, RotateCcw, Trash2, TriangleAlert } from "lucide-react"
import { useState, type ReactNode } from "react"
import { useTranslation } from "react-i18next"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Switch } from "@/components/ui/switch"
import { usePluginSettingsStatus } from "@/hooks/usePluginSettings"
import { usePluginEnable, useRetryPluginFailed, useRunAllPlugin } from "@/hooks/usePlugins"
import { errorKey } from "@/lib/errors"
import { formatNumber } from "@/lib/format"
import type { PluginInfo, PluginShape, PluginTaskCount } from "@/lib/ipc-plugin"
import { TMDB_PERMISSION } from "@/lib/ipc-contract-tmdb"
import { usePermissionLabel } from "./pluginPermissions"
import { PluginCopySourceDialog } from "./PluginCopySourceDialog"
import { PluginEnableConsentDialog } from "./PluginEnableConsentDialog"
import { PluginMergeNotice } from "./PluginMergeNotice"
import { enrichmentOf } from "./pluginGroups"
import { PluginRevertDialog } from "./PluginRevertDialog"
import { PluginRowMenu } from "./PluginRowMenu"
import { PluginScopeField } from "./PluginScopeField"
import { PluginSettingsButton } from "./PluginSettingsButton"
import { PluginSettingsInfo } from "./PluginSettingsInfo"
import { TmdbCardSection } from "./tmdb/TmdbCardSection"

/** 전체 실행 대상 — 내보내기 제공자는 대기열 작업이 아니라 선택 자산 내보내기로만 쓴다 */
const runnableProviders = (plugin: PluginInfo) => plugin.providers.filter((p) => p.kind !== "export")

/**
 * 설치된 플러그인 한 카드 — 제목·버전·출처(기본 제공/사용자 설치)·미서명·ID·권한·활성 스위치 / 작업 수·재시도·전체 실행·⋯ 메뉴·제거. 작업 실패는 카드 안 인라인.
 * 기본 제공 플러그인은 켜기 전에 권한 동의 Dialog 를 거친다(O3). 기본 제공본은 미서명 경고 대신 "기본 제공" 배지를 보인다.
 * 확장(보강) 플러그인은 "확장" 배지를 달고, 구성 플러그인 카드 안에 묶이면(`nested`) 작은 카드로 보인다. 붙일 대상이 없으면(`orphanShape`) 경고를 보인다.
 */
export function PluginRow({
  plugin,
  counts,
  onUninstall,
  retiredIntoName,
  extensions,
  nested = false,
  orphanShape = null,
}: {
  plugin: PluginInfo
  counts: PluginTaskCount | undefined
  onUninstall: () => void
  /** 은퇴한 플러그인이 통합된 대상의 표시 이름 — 목록에 없으면 생략(id 로 대체) */
  retiredIntoName?: string
  /** 이 카드 안에 묶어 보일 확장 블록(`PluginExtensions`) — 있으면 이관 안내도 그 블록 안에서 보인다 */
  extensions?: ReactNode
  /** 구성 플러그인 카드 안에 중첩된 확장 카드 */
  nested?: boolean
  /** 붙일 대상(이 형태를 만드는 켜진 플러그인)이 없는 확장 카드 — 경고 안내를 보인다 */
  orphanShape?: PluginShape | null
}) {
  const { t } = useTranslation()
  const permissionLabel = usePermissionLabel()
  const runAll = useRunAllPlugin()
  const retry = useRetryPluginFailed()
  const [error, setError] = useState<unknown>(null)
  const [dialog, setDialog] = useState<"copy" | "revert" | null>(null)
  const enable = usePluginEnable(plugin, setError)
  const usable = plugin.status === "ok"
  const pending = counts?.pending ?? 0
  const failed = counts?.failed ?? 0
  const providers = runnableProviders(plugin)
  const scoped = plugin.scope.mode === "folders"
  const granted = plugin.permissions.filter((p) => plugin.granted.includes(p))
  const track = { onMutate: () => setError(null), onError: (e: unknown) => setError(e) }
  const settings = usePluginSettingsStatus(plugin)
  // `meta.tmdb` 는 켜기와 무관 — TMDB 동의는 카드의 TMDB 영역에서만 받는다
  const metaTmdb = plugin.permissions.includes(TMDB_PERMISSION)
  const extension = enrichmentOf(plugin) !== null
  // 은퇴한 동봉 플러그인 — 통합 대상이 같은 일을 하므로 다시 켜 트리를 중복시키지 못하게 한다(이미 켜져 있으면 끌 수는 있다)
  const retired = plugin.retiredInto !== null
  const mergedName = retiredIntoName ?? plugin.retiredInto ?? ""
  // 설정이 바뀐 뒤 실행 가능한 모든 provider 를 차례로 다시 실행 — 하나가 실패하면 거기서 멈추고 카드에 표시
  const runAllProviders = async () => {
    setError(null)
    try {
      for (const provider of providers) await runAll.mutateAsync({ pluginId: plugin.id, providerId: provider.id })
    } catch (e) {
      setError(e)
    }
  }

  return (
    <li className={nested ? "flex flex-col gap-2 rounded-lg border border-border bg-muted/30 p-3" : "flex flex-col gap-2 rounded-xl border border-border p-4"}>
      <div className="flex items-center justify-between gap-4">
        <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
          <h3 className="min-w-0 text-sm font-semibold break-all">{plugin.displayName}</h3>
          <span className="text-xs text-muted-foreground">v{plugin.version}</span>
          {plugin.origin === "bundled" ? (
            <Badge variant="secondary" className="rounded-sm">
              {t("settings.plugins.origin.bundled")}
            </Badge>
          ) : (
            plugin.unsigned && (
              <Badge variant="destructive" className="rounded-sm">
                <TriangleAlert aria-hidden="true" />
                {t("settings.plugins.unsigned")}
              </Badge>
            )
          )}
          {plugin.origin === "user" && plugin.bundledAvailable && (
            <Badge variant="outline" className="rounded-sm">
              {t("settings.plugins.origin.user")}
            </Badge>
          )}
          {extension && (
            <Badge variant="outline" className="rounded-sm">
              {t("settings.plugins.role.extension")}
            </Badge>
          )}
          {plugin.status !== "ok" && (
            <Badge variant="outline" className="rounded-sm">
              {t(`settings.plugins.status.${plugin.status}`)}
            </Badge>
          )}
          {retired && (
            <Badge variant="secondary" className="rounded-sm">
              {t("settings.plugins.merged.badge", { name: mergedName })}
            </Badge>
          )}
        </div>
        <Switch
          checked={plugin.enabled}
          disabled={!usable || enable.pending || (retired && !plugin.enabled)}
          aria-label={t("settings.plugins.enableLabel", { name: plugin.displayName })}
          onCheckedChange={(enabled) => {
            setError(null)
            enable.request(enabled)
          }}
        />
      </div>
      <p className="text-xs break-all text-muted-foreground">{plugin.id}</p>
      {plugin.description && <p className="text-xs break-keep text-muted-foreground">{plugin.description}</p>}
      {retired && <p className="text-xs break-keep text-muted-foreground">{t("settings.plugins.merged.hint", { name: mergedName })}</p>}
      <p className="text-xs break-keep">
        {t("settings.plugins.permissions", { list: granted.length > 0 ? granted.map(permissionLabel).join(" · ") : t("settings.plugins.permissionsNone") })}
      </p>
      <PluginScopeField plugin={plugin} onStart={() => setError(null)} onError={setError} />
      {orphanShape !== null && (
        <p role="note" className="flex items-start gap-1.5 text-xs break-keep text-muted-foreground">
          <TriangleAlert aria-hidden="true" className="mt-0.5 size-3.5 shrink-0" />
          {t("settings.plugins.extensions.noTarget", { shape: orphanShape })}
        </p>
      )}
      {extensions === undefined && <PluginMergeNotice plugin={plugin} />}
      {metaTmdb && !retired && <TmdbCardSection plugin={plugin} />}
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2 text-xs">
          <span>{t("settings.plugins.counts", { pending: formatNumber(pending), failed: formatNumber(failed) })}</span>
          {failed > 0 && (
            <Button size="xs" variant="outline" disabled={retry.isPending} onClick={() => retry.mutate(plugin.id, track)}>
              <RotateCcw aria-hidden="true" />
              {t("settings.plugins.retry")}
            </Button>
          )}
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <PluginSettingsButton plugin={plugin} status={settings.data} onStart={() => setError(null)} onError={setError} />
          {providers.map((provider) => (
            <Button
              key={provider.id}
              size="sm"
              variant="outline"
              disabled={!plugin.enabled || !usable || runAll.isPending}
              onClick={() => runAll.mutate({ pluginId: plugin.id, providerId: provider.id }, track)}
            >
              <Play aria-hidden="true" />
              {providers.length > 1
                ? scoped
                  ? t("settings.plugins.runAllScopedNamed", { name: provider.title })
                  : t("settings.plugins.runAllNamed", { name: provider.title })
                : scoped
                  ? t("settings.plugins.runAllScoped")
                  : t("settings.plugins.runAll")}
            </Button>
          ))}
          <PluginRowMenu plugin={plugin} onCopy={() => setDialog("copy")} onRevert={() => setDialog("revert")} />
          <Button size="sm" variant="outline" onClick={onUninstall}>
            <Trash2 aria-hidden="true" />
            {t("settings.plugins.remove")}
          </Button>
        </div>
      </div>
      <PluginSettingsInfo
        status={settings.data}
        canRunAll={plugin.enabled && usable && providers.length > 0}
        runningAll={runAll.isPending}
        onRunAll={() => void runAllProviders()}
      />
      {error !== null && (
        <p role="alert" className="text-xs text-destructive">
          {t(errorKey(error))}
        </p>
      )}
      {extensions}
      <PluginEnableConsentDialog
        plugin={plugin}
        open={enable.consentOpen}
        pending={enable.consentPending}
        error={enable.consentError}
        onConfirm={enable.confirm}
        onCancel={enable.cancel}
      />
      <PluginCopySourceDialog plugin={dialog === "copy" ? plugin : null} onClose={() => setDialog(null)} />
      <PluginRevertDialog plugin={dialog === "revert" ? plugin : null} onClose={() => setDialog(null)} />
    </li>
  )
}
