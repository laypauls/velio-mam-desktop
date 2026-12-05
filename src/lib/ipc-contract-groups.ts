// 라이브러리 그룹 계약 — Rust `crates/mam-core/src/library_groups` · `src-tauri/src/library_group_commands.rs` 와 같은 형태.
// 공유 픽스처: `src-tauri/src/library_groups_ipc_fixture.json` (T-ui-libgrp-02 ↔ Rust T-libgrp-61).

/** 사용자가 이름을 정하고 관리 폴더를 연결한 표시용 묶음 — 원본·분류와 무관하다 */
export interface LibraryGroup {
  groupId: number
  name: string
  sortOrder: number
  /** 연결 관리 폴더(제거 중 제외, 숨김 포함). 오름차순 */
  folderIds: number[]
  /** 숨김·제거 중 제외 연결 폴더의 자산 수(활성 위치 + present) = 그룹 갤러리 기본 필터 total */
  assetCount: number
}

export const LIBRARY_GROUP_NAME_MAX = 64
export const LIBRARY_GROUP_FOLDERS_MAX = 500

/**
 * 그룹 command. 오류: `invalid_input`(name·folderIds·groupIds) / `already_registered`(같은 이름) / `not_found`.
 * `update` 의 patch 가 비면 현재 값을 돌려준다.
 */
export interface LibraryGroupsApi {
  libraryGroupsList(): Promise<LibraryGroup[]>
  libraryGroupCreate(name: string, folderIds: number[]): Promise<LibraryGroup>
  libraryGroupUpdate(groupId: number, patch: { name?: string; folderIds?: number[] }): Promise<LibraryGroup>
  libraryGroupDelete(groupId: number): Promise<void>
  /** 현재 그룹 전체의 순열이어야 한다 */
  libraryGroupReorder(groupIds: number[]): Promise<void>
}
