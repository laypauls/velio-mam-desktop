import { invoke } from "@tauri-apps/api/core"
import type { LibraryGroup } from "./ipc-contract-groups"

// 라이브러리 그룹 래퍼 — `ipc.ts` 가 다시 내보낸다. 정본 계약: `ipc-contract-groups.ts`.

export { LIBRARY_GROUP_FOLDERS_MAX, LIBRARY_GROUP_NAME_MAX } from "./ipc-contract-groups"
export type { LibraryGroup, LibraryGroupsApi } from "./ipc-contract-groups"

/** 그룹 목록 (`sortOrder`, `groupId` 순) */
export function libraryGroupsList(): Promise<LibraryGroup[]> {
  return invoke<LibraryGroup[]>("library_groups_list")
}

/** 그룹 생성 — 같은 이름 → already_registered, 이름 형식·없는 폴더 → invalid_input("name"/"folderIds") */
export function libraryGroupCreate(name: string, folderIds: number[]): Promise<LibraryGroup> {
  return invoke<LibraryGroup>("library_group_create", { name, folderIds })
}

/** 이름·연결 폴더 수정 — 생략한 키는 보내지 않는다(서버는 둘 다 없으면 no-op). 폴더는 전체 교체 */
export function libraryGroupUpdate(groupId: number, patch: { name?: string; folderIds?: number[] }): Promise<LibraryGroup> {
  return invoke<LibraryGroup>("library_group_update", {
    groupId,
    ...(patch.name !== undefined ? { name: patch.name } : {}),
    ...(patch.folderIds !== undefined ? { folderIds: patch.folderIds } : {}),
  })
}

/** 그룹만 삭제한다 — 폴더·파일은 그대로 */
export function libraryGroupDelete(groupId: number): Promise<void> {
  return invoke<void>("library_group_delete", { groupId })
}

export function libraryGroupReorder(groupIds: number[]): Promise<void> {
  return invoke<void>("library_group_reorder", { groupIds })
}
