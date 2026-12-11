import { useMutation, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query"
import { useApi } from "@/lib/api"
import type { LibraryGroup } from "@/lib/ipc-contract-groups"
import { useSearchStore } from "@/stores"
import { qk } from "./keys"

/** 라이브러리 그룹 목록 (`sortOrder` 순) — 그룹 변경·폴더 숨김·자산 수 변화가 `qk.libraryGroups` 를 무효화한다. */
export function useLibraryGroups() {
  const api = useApi()
  return useQuery({ queryKey: qk.libraryGroups, queryFn: () => api.libraryGroupsList(), retry: false })
}

/**
 * 그룹 변경 뒤 무효화 — 목록, 그룹 구성 트리(전체 구성 접두), 보던 그룹이면 갤러리 질의를 "오래됨"으로만 표시한다
 * (연결 폴더가 바뀌면 같은 키로 옛 커서를 다시 받지 않도록 `refetchType: "none"`).
 */
export function invalidateGroups(qc: QueryClient, groupId?: number): void {
  void qc.invalidateQueries({ queryKey: qk.libraryGroups })
  void qc.invalidateQueries({ queryKey: qk.struct.all })
  const view = useSearchStore.getState().view
  const viewing = (view.kind === "group" || view.kind === "structNode") && view.groupId !== undefined && (groupId === undefined || view.groupId === groupId)
  if (viewing) void qc.invalidateQueries({ queryKey: qk.search, refetchType: "none" })
}

/** 오류는 Dialog 가 인라인으로 보여줄 수 있게 mutation.error 로 남긴다. */
export function useCreateGroup() {
  const api = useApi()
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (v: { name: string; folderIds: number[] }) => api.libraryGroupCreate(v.name, v.folderIds),
    onSuccess: () => invalidateGroups(qc),
  })
}

export function useUpdateGroup() {
  const api = useApi()
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (v: { groupId: number; patch: { name?: string; folderIds?: number[] } }) => api.libraryGroupUpdate(v.groupId, v.patch),
    onSuccess: (_g, v) => invalidateGroups(qc, v.groupId),
  })
}

export function useDeleteGroup() {
  const api = useApi()
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (groupId: number) => api.libraryGroupDelete(groupId),
    onSuccess: (_r, groupId) => invalidateGroups(qc, groupId),
  })
}

/** 재정렬은 구성 트리·갤러리에 영향이 없다 — 목록만 다시 받는다. */
export function useReorderGroups() {
  const api = useApi()
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (groupIds: number[]) => api.libraryGroupReorder(groupIds),
    onSettled: () => void qc.invalidateQueries({ queryKey: qk.libraryGroups }),
  })
}

/** 그룹 한 건 — 목록에서 찾는다 (없으면 undefined) */
export function useLibraryGroup(groupId: number | null): LibraryGroup | undefined {
  const q = useLibraryGroups()
  return groupId === null ? undefined : q.data?.find((g) => g.groupId === groupId)
}
