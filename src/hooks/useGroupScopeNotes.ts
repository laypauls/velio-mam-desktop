import { useQuery } from "@tanstack/react-query"
import { pluginList } from "@/lib/ipc-plugin"
import { qk } from "./keys"
import { useFolders } from "./useLibrary"
import { useStructTrees } from "./useStruct"

export interface ScopeNote {
  pluginId: string
  pluginName: string
  /** 선택한 폴더 중 플러그인 적용 범위 밖(= 분류되지 않는) 폴더 수 */
  count: number
}

/**
 * 연결(또는 선택)한 관리 폴더 중 구성 플러그인의 적용 범위(`scope.mode === "folders"`) 밖인 폴더 수 — 플러그인별.
 * 범위가 "전체"이거나 숨김 폴더만 밖이면 비어 있다. 활성 구성(`struct_trees`)이 있는 플러그인만 대상이다.
 * 플러그인 목록은 `usePluginList` 와 같은 키를 쓰되 이벤트 구독은 하지 않는다(그룹마다 마운트되므로).
 */
export function useGroupScopeNotes(folderIds: readonly number[]): ScopeNote[] {
  const plugins = useQuery({ queryKey: qk.plugins, queryFn: pluginList, retry: false }).data
  const trees = useStructTrees().data
  const folders = useFolders().data
  if (!plugins || !trees) return []
  const hidden = new Set((folders ?? []).filter((f) => f.hidden).map((f) => f.folderId))
  const visible = folderIds.filter((id) => !hidden.has(id))
  const notes: ScopeNote[] = []
  const seen = new Set<string>()
  for (const tree of trees) {
    if (seen.has(tree.pluginId)) continue
    seen.add(tree.pluginId)
    const scope = plugins.find((p) => p.id === tree.pluginId)?.scope
    if (!scope || scope.mode !== "folders") continue
    const count = visible.filter((id) => !scope.folderIds.includes(id)).length
    if (count > 0) notes.push({ pluginId: tree.pluginId, pluginName: tree.pluginName, count })
  }
  return notes
}
