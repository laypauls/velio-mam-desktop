import * as ipc from "@/lib/ipc-groups"
import type { LibraryGroupsApi } from "@/lib/ipc-contract-groups"

/** 라이브러리 그룹 command 구현 — `ipc-groups.ts` 래퍼에 위임하고 reject 를 `CommandError` 로 정규화한다. */
export function createTauriGroups(guard: <T>(p: Promise<T>) => Promise<T>): LibraryGroupsApi {
  return {
    libraryGroupsList: () => guard(ipc.libraryGroupsList()),
    libraryGroupCreate: (name, folderIds) => guard(ipc.libraryGroupCreate(name, folderIds)),
    libraryGroupUpdate: (groupId, patch) => guard(ipc.libraryGroupUpdate(groupId, patch)),
    libraryGroupDelete: (groupId) => guard(ipc.libraryGroupDelete(groupId)),
    libraryGroupReorder: (groupIds) => guard(ipc.libraryGroupReorder(groupIds)),
  }
}
