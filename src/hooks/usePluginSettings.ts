import { useEffect } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import { useTranslation } from "react-i18next"
import { toast } from "sonner"
import { pluginOpenSettings, pluginSettingsStatus, type PluginInfo } from "@/lib/ipc-plugin"
import { qk } from "./keys"

/**
 * 플러그인 설정 파일 상태. 외부 편집기에서 저장하고 돌아오면(창 포커스) 다시 받는다.
 * 조회 실패(구 백엔드·일시 오류)는 `data` 가 없는 상태로 두고 재시도하지 않는다 — 카드의 다른 기능을 막지 않는다.
 */
export function usePluginSettingsStatus(plugin: PluginInfo) {
  const qc = useQueryClient()
  const enabled = plugin.status !== "broken"
  const queryKey = qk.pluginSettings(plugin.id)
  const query = useQuery({
    queryKey,
    queryFn: () => pluginSettingsStatus(plugin.id),
    enabled,
    // visibilitychange 만 듣는다(탭 전환) — WebView2 는 다른 앱 창으로 갔다 와도 visibility 가 안 바뀌어 아래 window focus 가 보완한다
    refetchOnWindowFocus: true,
    staleTime: 0,
    retry: false,
  })
  const { refetch } = query
  const id = plugin.id

  useEffect(() => {
    if (!enabled) return
    const onFocus = () => {
      // 조회 중이면 건너뛴다(visibilitychange 와 겹치거나 포커스가 연달아 와도 요청 1건). 실패는 이전 data 를 유지한다
      if (qc.isFetching({ queryKey: qk.pluginSettings(id) }) > 0) return
      void refetch()
    }
    window.addEventListener("focus", onFocus)
    return () => window.removeEventListener("focus", onFocus)
  }, [enabled, id, qc, refetch])

  return query
}

/** 설정 파일 열기 — 성공하면 상태를 다시 받고, 연결 편집기가 없어 탐색기로 위치를 보여 줬으면 안내 toast. 실패는 호출자가 `mutate` 의 `onError` 로 받는다 */
export function useOpenPluginSettings(pluginId: string) {
  const { t } = useTranslation()
  const qc = useQueryClient()
  return useMutation({
    mutationFn: () => pluginOpenSettings(pluginId),
    onSuccess: (r) => {
      if (r.action === "revealed") toast.info(t("settings.plugins.settingsFile.revealed"))
      return qc.invalidateQueries({ queryKey: qk.pluginSettings(pluginId) })
    },
  })
}
