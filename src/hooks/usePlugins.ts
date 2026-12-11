import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import { useEffect, useState } from "react"
import { useTranslation } from "react-i18next"
import { toast } from "sonner"
import { useApi } from "@/lib/api"
import { errorKey, isCommandError } from "@/lib/errors"
import {
  onPluginChanged,
  pluginGrantPermissions,
  pluginInspectDir,
  pluginInstall,
  pluginDismissMergeNotice,
  pluginList,
  pluginListBundled,
  pluginReinstallBundled,
  pluginRetryFailed,
  pluginRunAll,
  pluginSetEnabled,
  pluginSetScope,
  pluginTaskCounts,
  pluginUninstall,
  type PluginInfo,
  type PluginPreview,
  type PluginScope,
} from "@/lib/ipc-plugin"
import { TMDB_PERMISSION } from "@/lib/ipc-contract-tmdb"
import { useJobSummary } from "./useJobSummary"
import { qk } from "./keys"

/** 설치된 플러그인 목록. `plugin://changed`(설치·활성·권한·자동 비활성)를 구독해 목록과 작업 수를 다시 받는다. */
export function usePluginList() {
  const qc = useQueryClient()
  useEffect(() => {
    let disposed = false
    let unlisten: (() => void) | null = null
    onPluginChanged(() => {
      void qc.invalidateQueries({ queryKey: qk.plugins })
      void qc.invalidateQueries({ queryKey: qk.pluginCounts })
      void qc.invalidateQueries({ queryKey: qk.bundledPlugins })
    })
      .then((fn) => {
        if (disposed) fn()
        else unlisten = fn
      })
      .catch(() => undefined) // 이벤트를 못 받아도 목록은 열 때·변경 때 다시 받는다
    return () => {
      disposed = true
      unlisten?.()
    }
  }, [qc])
  return useQuery({ queryKey: qk.plugins, queryFn: pluginList })
}

/** 플러그인별 대기·실패 수. 작업 요약(`jobs://progress`)의 plugin 종류 수가 바뀔 때만 다시 조회한다 — 별도 폴링 없음. */
export function usePluginCounts() {
  const jobs = useJobSummary()
  const c = jobs.data?.counts.plugin
  const signature = c ? `${c.pending}/${c.running}/${c.failed}` : ""
  return useQuery({ queryKey: [...qk.pluginCounts, signature], queryFn: pluginTaskCounts, placeholderData: keepPreviousData })
}

/** 목록·작업 수·작업 요약을 함께 갱신 */
function useRefreshPlugins() {
  const qc = useQueryClient()
  return () =>
    Promise.all([
      qc.invalidateQueries({ queryKey: qk.plugins }),
      qc.invalidateQueries({ queryKey: qk.pluginCounts }),
      qc.invalidateQueries({ queryKey: qk.jobs }),
      qc.invalidateQueries({ queryKey: qk.bundledPlugins }),
    ])
}

export function useSetPluginEnabled() {
  const refresh = useRefreshPlugins()
  return useMutation({
    mutationFn: (v: { pluginId: string; enabled: boolean }) => pluginSetEnabled(v.pluginId, v.enabled),
    onSuccess: () => refresh(),
  })
}

export function useSetPluginScope() {
  const refresh = useRefreshPlugins()
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (v: { pluginId: string; scope: PluginScope }) => pluginSetScope(v.pluginId, v.scope),
    // 적용 범위가 바뀌면 구성 트리의 건수·노드가 바뀐다
    onSuccess: () => Promise.all([refresh(), qc.invalidateQueries({ queryKey: qk.struct.all })]),
  })
}

export function useRunAllPlugin() {
  const { t } = useTranslation()
  const refresh = useRefreshPlugins()
  return useMutation({
    mutationFn: (v: { pluginId: string; providerId: string }) => pluginRunAll(v.pluginId, v.providerId),
    onSuccess: (r) => {
      toast.success(t(r.started ? "settings.plugins.runAllStarted" : "settings.plugins.runAllAlready"))
      return refresh()
    },
  })
}

export function useRetryPluginFailed() {
  const { t } = useTranslation()
  const refresh = useRefreshPlugins()
  return useMutation({
    mutationFn: (pluginId: string) => pluginRetryFailed(pluginId),
    onSuccess: (count) => {
      toast.success(t("settings.plugins.retried", { count }))
      return refresh()
    },
  })
}

export function useUninstallPlugin() {
  const { t } = useTranslation()
  const refresh = useRefreshPlugins()
  return useMutation({
    mutationFn: (v: { pluginId: string; keepData: boolean }) => pluginUninstall(v.pluginId, v.keepData),
    onSuccess: () => {
      toast.success(t("settings.plugins.uninstalled"))
      return refresh()
    },
  })
}

interface InstallSession {
  dir: string
  /** 검사가 실패하면 null — 오류는 `error` */
  preview: PluginPreview | null
  error: unknown
}

/**
 * 설치 흐름: 폴더 선택 → `plugin_inspect_dir` → (동의 Dialog) → `plugin_install`.
 * 선택 취소는 아무것도 하지 않는다. 폴더 선택 실패는 toast, 검사·설치 실패는 Dialog 안 인라인(+ toast 보조).
 * 동의한 권한 = 미리보기가 요청한 전체 권한(부분 동의 없음).
 */
export function usePluginInstall() {
  const api = useApi()
  const { t } = useTranslation()
  const refresh = useRefreshPlugins()
  const [session, setSession] = useState<InstallSession | null>(null)
  const [picking, setPicking] = useState(false)

  const install = useMutation({
    mutationFn: ({ dir, preview }: { dir: string; preview: PluginPreview }) =>
      pluginInstall(dir, preview.id, preview.version, preview.permissions),
    onSuccess: async (info) => {
      toast.success(t("settings.plugins.installed", { name: info.displayName }))
      setSession(null)
      await refresh()
    },
    onError: (e) => void toast.error(t(errorKey(e))),
  })

  const start = async () => {
    setPicking(true)
    try {
      let dir: string | null
      try {
        dir = await api.pickDirectory()
      } catch (e) {
        toast.error(t(errorKey(e)))
        return
      }
      if (dir === null) return
      install.reset()
      try {
        setSession({ dir, preview: await pluginInspectDir(dir), error: null })
      } catch (e) {
        setSession({ dir, preview: null, error: e })
        toast.error(t(errorKey(e)))
      }
    } finally {
      setPicking(false)
    }
  }

  return {
    session,
    picking,
    installing: install.isPending,
    installError: install.isError ? install.error : null,
    start,
    confirm: () => {
      if (session?.preview) install.mutate({ dir: session.dir, preview: session.preview })
    },
    close: () => {
      install.reset()
      setSession(null)
    },
  }
}

export type PluginInstallFlow = ReturnType<typeof usePluginInstall>

/** 앱에 동봉된 플러그인 목록(설치 여부·제거 기록) — 제거된 기본 플러그인 안내 배너가 쓴다 */
export function useBundledPlugins() {
  return useQuery({ queryKey: qk.bundledPlugins, queryFn: () => pluginListBundled(), retry: false })
}

/** 기본 제공본 (다시) 설치 — 제거한 기본 플러그인 복구, 사용자 설치본을 기본 제공본으로 되돌리기에 같이 쓴다 */
export function useReinstallBundled() {
  const { t } = useTranslation()
  const refresh = useRefreshPlugins()
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (pluginId: string) => pluginReinstallBundled(pluginId),
    onSuccess: (info) => {
      toast.success(t("settings.plugins.reinstalled", { name: info.displayName }))
      void qc.invalidateQueries({ queryKey: qk.struct.all })
      return refresh()
    },
    onError: (e) => void toast.error(t(errorKey(e))),
  })
}

/** 이관 안내 닫기 — 닫은 사실은 호스트가 저장하므로 목록을 다시 받으면 안내가 사라진다. 실패는 호출한 쪽이 인라인으로 보인다 */
export function useDismissMergeNotice() {
  const refresh = useRefreshPlugins()
  return useMutation({
    mutationFn: (pluginId: string) => pluginDismissMergeNotice(pluginId),
    onSuccess: () => refresh(),
  })
}

/** 권한 Dialog 로 허용하는 권한 — `meta.tmdb` 는 카드의 TMDB 동의로만 허용되므로 켜기를 막지도, 요청에 싣지도 않는다 */
const dialogGrantable = (plugin: PluginInfo) => plugin.permissions.filter((p) => p !== TMDB_PERMISSION)

/**
 * 켜기 흐름 — 기본 제공 플러그인은 선언한 권한을 **모두** 허용해야 켤 수 있다(O3).
 * 켜기 요청 → (허용되지 않은 권한이 있으면) 동의 Dialog → 전부 허용 → 켜기. 동의를 취소하면 꺼진 채로 남는다.
 * 사용자 설치본은 일부 권한만 허용해도 켤 수 있어 바로 켠다. 서버가 `plugin_consent_required` 를 돌려줘도 같은 Dialog 를 연다(화면 값이 낡았을 때).
 */
export function usePluginEnable(plugin: PluginInfo, onError: (e: unknown) => void) {
  const refresh = useRefreshPlugins()
  const [consent, setConsent] = useState(false)
  const enable = useMutation({
    mutationFn: (v: { enabled: boolean }) => pluginSetEnabled(plugin.id, v.enabled),
    onSuccess: () => refresh(),
    onError: (e) => {
      if (isCommandError(e) && e.code === "plugin_consent_required") setConsent(true)
      else onError(e)
    },
  })
  const grantAndEnable = useMutation({
    mutationFn: async () => {
      await pluginGrantPermissions(plugin.id, dialogGrantable(plugin))
      return pluginSetEnabled(plugin.id, true)
    },
    onSuccess: () => {
      setConsent(false)
      return refresh()
    },
  })
  const needsConsent = plugin.origin === "bundled" && dialogGrantable(plugin).some((p) => !plugin.granted.includes(p))
  return {
    consentOpen: consent,
    pending: enable.isPending || grantAndEnable.isPending,
    consentPending: grantAndEnable.isPending,
    consentError: grantAndEnable.isError ? grantAndEnable.error : null,
    request: (enabled: boolean) => {
      if (enabled && needsConsent) setConsent(true)
      else enable.mutate({ enabled })
    },
    confirm: () => grantAndEnable.mutate(),
    cancel: () => {
      grantAndEnable.reset()
      setConsent(false)
    },
  }
}
