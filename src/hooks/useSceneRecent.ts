import { useCallback } from "react"
import { MAX_SCENE_RECENT } from "@/lib/ipc-contract-moments"
import { useSettings, useUpdateSettings } from "./useSettings"

/** 최근 장면 검색어 갱신 규칙 — trim, 빈 값 무시, 중복 제거 후 맨 앞, 최대 8개 */
export function pushRecent(list: readonly string[], query: string): string[] {
  const q = query.trim()
  if (q === "") return [...list]
  return [q, ...list.filter((x) => x !== q)].slice(0, MAX_SCENE_RECENT)
}

/** 설정 `sceneRecentSearches` 에 저장되는 최근 장면 검색 — 재시작 후에도 유지된다 */
export function useSceneRecent() {
  const settings = useSettings().data
  const { mutate } = useUpdateSettings({ silent: true })
  const recent = settings?.sceneRecentSearches ?? []
  const add = useCallback(
    (query: string) => {
      if (settings === undefined || query.trim() === "") return
      mutate({ sceneRecentSearches: pushRecent(settings.sceneRecentSearches, query) })
    },
    [settings, mutate]
  )
  const clear = useCallback(() => mutate({ sceneRecentSearches: [] }), [mutate])
  return { recent, add, clear }
}
