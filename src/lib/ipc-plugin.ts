import { invoke } from "@tauri-apps/api/core"
import { listen, type UnlistenFn } from "@tauri-apps/api/event"
import {
  PLUGIN_CHANGED_EVENT,
  STRUCT_CHANGED_EVENT,
  type BundledPluginInfo,
  type ExportResult,
  type PluginChanged,
  type PluginCommandResult,
  type PluginContributions,
  type PluginInfo,
  type PluginPermission,
  type PluginPreview,
  type PluginScope,
  type PluginSettingsOpenResult,
  type PluginSettingsStatus,
  type PluginTaskCount,
  type RunAllResult,
  type StructAssetInfo,
  type StructChanged,
  type StructChildrenPage,
  type StructMergeInfo,
  type StructNodeMatch,
  type StructNodePath,
  type StructSeriesPage,
  type StructTreeInfo,
} from "./ipc-contract-plugin"
import type { SearchIndex } from "./ipc-contract"

export { PLUGIN_CHANGED_EVENT, PLUGIN_PERMISSIONS, STRUCT_ASSET_INFO_MAX, STRUCT_CHANGED_EVENT, STRUCT_MAX_ASSETS } from "./ipc-contract-plugin"
export type {
  BundledPluginInfo,
  ChangeReason,
  EnrichmentRef,
  ExportResult,
  PluginApi,
  PluginAssetKind,
  PluginChanged,
  PluginCommandInfo,
  PluginCommandResult,
  PluginContributions,
  PluginEnrichmentInfo,
  PluginEnrichSource,
  PluginErrorCode,
  PluginExportProviderEntry,
  PluginInfo,
  PluginMenuItem,
  PluginMergeNotice,
  PluginPermission,
  PluginPreview,
  PluginOrigin,
  PluginProviderInfo,
  PluginScope,
  PluginShape,
  PluginSettingsIssue,
  PluginSettingsIssueKind,
  PluginSettingsOpenResult,
  PluginSettingsStatus,
  PluginStructureInfo,
  PluginTaskCount,
  RunAllResult,
  StructApi,
  StructAssetInfo,
  StructChanged,
  StructChildrenPage,
  StructExcludedBy,
  StructMergeInfo,
  StructNodeInfo,
  StructNodeMatch,
  StructNodePath,
  StructNodeRef,
  StructNodeSel,
  StructPathEntry,
  StructSeriesItem,
  StructSeriesPage,
  StructTreeInfo,
} from "./ipc-contract-plugin"

// 플러그인 래퍼 — `ipc.ts` 가 다시 내보낸다. 정본 계약: `ipc-contract-plugin.ts`.

/** 설치된 플러그인 목록 (깨진·비호환 포함) */
export function pluginList(): Promise<PluginInfo[]> {
  return invoke<PluginInfo[]>("plugin_list")
}

/** 설치 전 폴더 검사 — 매니페스트·권한·설치/업그레이드 구분. 아무것도 바꾸지 않는다 */
export function pluginInspectDir(dir: string): Promise<PluginPreview> {
  return invoke<PluginPreview>("plugin_inspect_dir", { dir })
}

/** 설치·업그레이드 — 미리보기와 id·버전이 다르면 invalid_input (검사 후 폴더 변경 방지) */
export function pluginInstall(
  dir: string,
  expectedId: string,
  expectedVersion: string,
  grantedPermissions: PluginPermission[],
): Promise<PluginInfo> {
  return invoke<PluginInfo>("plugin_install", { dir, expectedId, expectedVersion, grantedPermissions })
}

export function pluginSetEnabled(pluginId: string, enabled: boolean): Promise<PluginInfo> {
  return invoke<PluginInfo>("plugin_set_enabled", { pluginId, enabled })
}

/** 자동 처리 적용 범위 변경 — folders 는 비어 있지 않아야 하며 알 수 없는·등록 해제 중 폴더는 invalid_input */
export function pluginSetScope(pluginId: string, scope: PluginScope): Promise<PluginInfo> {
  return invoke<PluginInfo>("plugin_set_scope", { pluginId, scope })
}

/** 부여 권한을 통째로 교체 (매니페스트 요청 권한의 부분집합이어야 한다) */
export function pluginGrantPermissions(pluginId: string, permissions: PluginPermission[]): Promise<PluginInfo> {
  return invoke<PluginInfo>("plugin_grant_permissions", { pluginId, permissions })
}

/** 제거 — keepData 면 플러그인 저장 데이터를 남긴다 */
export function pluginUninstall(pluginId: string, keepData: boolean): Promise<void> {
  return invoke<void>("plugin_uninstall", { pluginId, keepData })
}

/** 선택 자산(0~10,000)에 명령 실행 */
export function pluginRunCommand(pluginId: string, commandId: string, assetIds: number[]): Promise<PluginCommandResult> {
  return invoke<PluginCommandResult>("plugin_run_command", { pluginId, commandId, assetIds })
}

/** 메뉴·내보내기 기여 항목 (활성+정상 플러그인만) */
export function pluginContributions(): Promise<PluginContributions> {
  return invoke<PluginContributions>("plugin_contributions")
}

/** 제공자를 전체 자산에 대해 대기열에 등록 */
export function pluginRunAll(pluginId: string, providerId: string): Promise<RunAllResult> {
  return invoke<RunAllResult>("plugin_run_all", { pluginId, providerId })
}

/** 내보내기 제공자로 선택 자산을 파일로 저장 */
export function pluginExport(pluginId: string, providerId: string, assetIds: number[], destPath: string): Promise<ExportResult> {
  return invoke<ExportResult>("plugin_export", { pluginId, providerId, assetIds, destPath })
}

/** 플러그인별 대기·실패 작업 수 — `jobs://progress` 의 `counts.plugin` 이 바뀌면 다시 조회한다 */
export function pluginTaskCounts(): Promise<PluginTaskCount[]> {
  return invoke<PluginTaskCount[]>("plugin_task_counts")
}

/** 실패 작업을 다시 대기열에 올리고 그 수를 돌려준다 */
export function pluginRetryFailed(pluginId: string): Promise<number> {
  return invoke<number>("plugin_retry_failed", { pluginId })
}

/** 설정 파일 상태 — 선언 여부·경로·오류·알 수 없는 항목·비밀 항목 존재 여부(값 없음)·마지막 실행 이후 변경 */
export function pluginSettingsStatus(pluginId: string): Promise<PluginSettingsStatus> {
  return invoke<PluginSettingsStatus>("plugin_settings_status", { pluginId })
}

/** 설정 파일을 (없으면 템플릿으로 만들어) 연다 — 연결 프로그램이 없으면 탐색기에서 위치를 보여 준다. 경로는 호스트가 정한다 */
export function pluginOpenSettings(pluginId: string): Promise<PluginSettingsOpenResult> {
  return invoke<PluginSettingsOpenResult>("plugin_open_settings", { pluginId })
}

/** `plugin://changed` 구독— 설치·활성·권한·자동 비활성 등 변경. 반환 함수로 해제한다 */
export function onPluginChanged(handler: (change: PluginChanged) => void): Promise<UnlistenFn> {
  return listen<PluginChanged>(PLUGIN_CHANGED_EVENT, (e) => handler(e.payload))
}

// ─── 기본(동봉) 플러그인 ─────────────────────────────────────────────────────

/** 앱에 동봉된 플러그인 목록 — 설치 여부·제거 기록(removed = 다시 설치하지 않는 상태) */
export function pluginListBundled(): Promise<BundledPluginInfo[]> {
  return invoke<BundledPluginInfo[]>("plugin_list_bundled")
}

/** 동봉본을 (다시) 설치한다 — 비활성·기존 허용 권한 ∩ 동봉 권한. 사용자 설치본을 되돌리는 데도 쓴다 */
export function pluginReinstallBundled(pluginId: string): Promise<PluginInfo> {
  return invoke<PluginInfo>("plugin_reinstall_bundled", { pluginId })
}

/** 이관 안내를 닫는다 — 닫은 사실이 저장돼 다시 뜨지 않는다(멱등). 통합 대상이 아닌 id 는 not_found */
export function pluginDismissMergeNotice(pluginId: string): Promise<PluginInfo> {
  return invoke<PluginInfo>("plugin_dismiss_merge_notice", { pluginId })
}

/** 동봉 소스를 `destDir/<폴더>` 로 복사한다(편집용 복사본) — 관리 폴더·앱 데이터와 겹치거나 이미 있으면 invalid_input */
export function pluginCopyBundledSource(pluginId: string, destDir: string): Promise<{ path: string }> {
  return invoke<{ path: string }>("plugin_copy_bundled_source", { pluginId, destDir })
}

// ─── 구성 보기 (structure provider) ──────────────────────────────────────────

/** 활성·정상 플러그인의 구성(트리) 목록 — 숨김 폴더 제외 건수 */
export function structTrees(groupId?: number | null): Promise<StructTreeInfo[]> {
  // groupId 가 없으면 키를 보내지 않는다 — 전역 요청의 wire payload 는 그대로
  return groupId == null ? invoke<StructTreeInfo[]>("struct_trees") : invoke<StructTreeInfo[]>("struct_trees", { groupId })
}

/** 자식 노드 한 페이지 — nodeId = null 이면 1단. limit 1..=500. groupId 가 있으면 그 그룹 안 건수 > 0 노드만 */
export function structChildren(
  pluginId: string,
  providerId: string,
  nodeId: number | null,
  cursor: string | null,
  limit: number,
  groupId?: number | null,
): Promise<StructChildrenPage> {
  return invoke<StructChildrenPage>("struct_children", { pluginId, providerId, nodeId, cursor, limit, ...(groupId != null ? { groupId } : {}) })
}

export function structNodePath(pluginId: string, providerId: string, nodeId: number, groupId?: number | null): Promise<StructNodePath> {
  return invoke<StructNodePath>("struct_node_path", { pluginId, providerId, nodeId, ...(groupId != null ? { groupId } : {}) })
}

/** 이동·합치기 Dialog 의 노드 검색 — query ≤ 100자, limit 1..=50 */
export function structFindNodes(pluginId: string, providerId: string, query: string, limit: number): Promise<StructNodeMatch[]> {
  return invoke<StructNodeMatch[]>("struct_find_nodes", { pluginId, providerId, query, limit })
}

/** 카드 보조 표시·제안 경로 — assetIds ≤ 200, 소속 없는 자산은 결과에서 빠진다 */
export function structAssetInfo(pluginId: string, providerId: string, assetIds: number[]): Promise<StructAssetInfo[]> {
  return invoke<StructAssetInfo[]>("struct_asset_info", { pluginId, providerId, assetIds })
}

/** 자산을 다른 노드로 옮긴다(nodeId = null 이면 구성에서 제외). reset = true 면 nodeId 를 무시하고 사용자 수정을 지운다 */
export function structMoveAsset(
  pluginId: string,
  providerId: string,
  assetIds: number[],
  nodeId: number | null,
  reset?: boolean,
): Promise<{ updated: number }> {
  return invoke<{ updated: number }>("struct_move_asset", { pluginId, providerId, assetIds, nodeId, ...(reset ? { reset: true } : {}) })
}

export function structAcceptSuggestion(pluginId: string, providerId: string, assetIds: number[]): Promise<{ updated: number }> {
  return invoke<{ updated: number }>("struct_accept_suggestion", { pluginId, providerId, assetIds })
}

/** from 을 to 에 합친다(같은 깊이만) — 최종 대상의 경로를 돌려준다 */
export function structMergeNode(pluginId: string, providerId: string, fromNodeId: number, toNodeId: number): Promise<StructNodePath> {
  return invoke<StructNodePath>("struct_merge_node", { pluginId, providerId, fromNodeId, toNodeId })
}

export function structUnmergeNode(pluginId: string, providerId: string, fromNodeId: number): Promise<void> {
  return invoke<void>("struct_unmerge_node", { pluginId, providerId, fromNodeId })
}

/** 이 노드로 합쳐진 원래 노드 목록 */
export function structNodeMerges(pluginId: string, providerId: string, nodeId: number): Promise<StructMergeInfo[]> {
  return invoke<StructMergeInfo[]>("struct_node_merges", { pluginId, providerId, nodeId })
}

/** 그룹 시리즈 카드 한 페이지 — 그룹의 모든 구성 트리 1단 노드를 제목 순으로 합친 목록. limit 1..=200, cursor 는 이전 응답의 nextCursor */
export function structGroupSeries(groupId: number, cursor: string | null, limit: number): Promise<StructSeriesPage> {
  return invoke<StructSeriesPage>("struct_group_series", { groupId, cursor, limit })
}

/** 그룹 시리즈 목록의 첫 글자 구간 (`kind: "initial"`) */
export function structGroupSeriesIndex(groupId: number): Promise<SearchIndex> {
  return invoke<SearchIndex>("struct_group_series_index", { groupId })
}

/** `plugin://struct-changed` 구독 — 구성 기록이 커밋되거나 구성 편집이 끝나면 온다(구성당 최대 1회/초) */
export function onStructChanged(handler: (change: StructChanged) => void): Promise<UnlistenFn> {
  return listen<StructChanged>(STRUCT_CHANGED_EVENT, (e) => handler(e.payload))
}
