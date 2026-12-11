import { useEffect } from "react"
import { isCommandError } from "@/lib/errors"
import { useSearchStore, useViewStore } from "@/stores"
import { useFacesEnabled } from "./useFaces"
import { useFolders } from "./useLibrary"
import { useSettings } from "./useSettings"
import { useLibraryGroups } from "./useLibraryGroups"
import { useGroupStructTrees, useStructNodePath, useStructTrees } from "./useStruct"

/**
 * 더 이상 보여 주면 안 되는 보기를 "전체" 로 돌린다. 섹션 패널이 접혀 있어도 동작해야 하므로 항상 마운트되는 AppShell 에서 쓴다 (레일·패널 구조에 의존하지 않는다).
 * - 보던 관리 폴더가 숨김이 됐다 (토글 성공 후 폴더 목록이 다시 로드될 때)
 * - 별점 메뉴가 꺼진 상태에서 별점 보기가 선택돼 있다
 * - 구성 노드 보기: 구성(트리)이 사라졌다(플러그인 꺼짐·제거·범위 변경) / 숫자 노드가 없어졌거나 보이는 자산이 0개다(숨김 폴더·이동·합치기). 가상 노드(분류되지 않음·확인 필요)는 구성 존재만
 * - 그룹 보기(그룹 안 구성 노드 포함): 그 그룹이 삭제됐다. 그룹 안 구성 노드는 그룹 기준 트리·경로로 위 규칙을 판정한다
 * 별점 메뉴가 꺼진 상태에서 레일의 마지막 섹션이 "rating", 얼굴 인식이 꺼진 상태에서 "people" 이면 "library" 로 보정한다(저장값도 함께 바뀐다).
 */
export function useViewGuards(): void {
  const view = useSearchStore((s) => s.view)
  const setView = useSearchStore((s) => s.setView)
  const folders = useFolders().data
  const ratingMenu = useSettings().data?.sidebarRatingMenu
  const ratingViewHidden = ratingMenu === false && view.kind === "rating"
  const folderViewHidden = view.kind === "folder" && (folders?.some((f) => f.folderId === view.folderId && f.hidden) ?? false)
  const section = useViewStore((s) => s.sidebarTab)
  const setSection = useViewStore((s) => s.setSidebarTab)
  const ratingSectionHidden = ratingMenu === false && section === "rating"
  // 얼굴 인식이 꺼진 것이 확인되면(상태 도착 전에는 건드리지 않는다) 인물 섹션을 라이브러리로 보정한다
  const peopleSectionHidden = useFacesEnabled() === false && section === "people"
  const structViewGone = useStructViewGone()
  const groupViewGone = useGroupViewGone()
  const reset = ratingViewHidden || folderViewHidden || structViewGone || groupViewGone
  useEffect(() => {
    if (reset) setView({ kind: "all" })
  }, [reset, setView])
  useEffect(() => {
    if (ratingSectionHidden || peopleSectionHidden) setSection("library")
  }, [ratingSectionHidden, peopleSectionHidden, setSection])
}

/** 지금 보는 구성 노드 보기를 더 보여 주면 안 되는가 — 조회가 성공한 뒤에만 판정한다(로딩·일시 오류로는 되돌리지 않는다) */
function useStructViewGone(): boolean {
  const view = useSearchStore((s) => s.view)
  const struct = view.kind === "structNode" ? view : null
  const groupId = struct?.groupId
  // 그룹 안 구성이면 그 그룹의 트리 목록·경로로 판정한다 (전역 목록에는 있어도 그룹 안에서는 사라질 수 있다)
  const globalTrees = useStructTrees()
  const groupTrees = useGroupStructTrees(groupId ?? null)
  const trees = groupId === undefined ? globalTrees : groupTrees
  const numericNode = struct !== null && typeof struct.node === "number" ? struct.node : null
  const path = useStructNodePath(numericNode === null ? null : struct?.pluginId ?? null, numericNode === null ? null : struct?.providerId ?? null, numericNode, groupId)
  if (struct === null) return false
  if (trees.isSuccess && !trees.data.some((t) => t.pluginId === struct.pluginId && t.providerId === struct.providerId)) return true
  if (numericNode === null) return false
  if (path.isError) return isCommandError(path.error) && path.error.code === "not_found"
  return path.isSuccess && path.data.count === 0
}

/** 보던 그룹(그룹 보기 또는 그룹 안 구성 노드)이 목록에서 사라졌는가 — 삭제됐다. 목록 조회가 성공한 뒤에만 판정한다 */
function useGroupViewGone(): boolean {
  const view = useSearchStore((s) => s.view)
  const groups = useLibraryGroups()
  const groupId = view.kind === "group" ? view.groupId : view.kind === "structNode" ? view.groupId : undefined
  return groupId !== undefined && groups.isSuccess && !groups.data.some((g) => g.groupId === groupId)
}
