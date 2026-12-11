/**
 * 플러그인 UI ↔ Rust 코어 계약. 정본: `docs/requests/2026-11/20261122-170245-architect-plugin-runtime-jobs-spec.md` §C3.
 * Rust 쪽: `crates/mam-plugin-runtime/src/api/{dto,mod}.rs`, `src-tauri/src/plugin_commands.rs`·`plugin_job_commands.rs`.
 * 공유 픽스처: `src-tauri/src/plugin_ipc_fixture.json` (양쪽 테스트가 같은 JSON 을 검증한다).
 * - 필드는 camelCase, 시각은 UTC Unix ms.
 */

import type { SearchIndex } from "./ipc-contract"

// ─── 권한·제공자 ─────────────────────────────────────────────────────────────

/** 플러그인이 요청·부여받을 수 있는 권한 — Rust 의 권한 문자열과 같다 */
export const PLUGIN_PERMISSIONS = [
  "asset.read.metadata",
  "asset.read.derived",
  "kv.read",
  "kv.write",
  "tag.write",
  "export.write",
  "asset.read.location",
  "meta.tmdb",
] as const
export type PluginPermission = (typeof PLUGIN_PERMISSIONS)[number]

export type PluginAssetKind = "image" | "video" | "audio"

export interface PluginProviderInfo {
  id: string
  title: string
  kind: "metadata" | "analysis" | "export" | "structure" | "enrichment"
  assetKinds: PluginAssetKind[]
  fileExtension: string | null
  /** kind = structure 일 때만 값이 있다(아니면 null) */
  structure: PluginStructureInfo | null
  /** kind = enrichment 일 때만 값이 있다(아니면 null) — 붙일 대상 노드 형태와 원천 */
  enrichment: PluginEnrichmentInfo | null
}

/** 구성 노드의 형태 — 호스트가 정한 닫힌 집합(1차 `series`) */
export type PluginShape = "series"
/** 보강 원천 — 호스트가 정한 닫힌 집합(1차 `tmdb`) */
export type PluginEnrichSource = "tmdb"

/** 보강(enrichment) provider 선언 — 같은 `shape` 의 구성 노드에 `source` 의 메타를 붙인다 */
export interface PluginEnrichmentInfo {
  targetShape: PluginShape
  source: PluginEnrichSource
}

/** 구성 트리·시리즈 카드에 붙는 보강 — pluginId = 동의·키·캐시·포스터 이미지를 가진 보강 플러그인(구성 플러그인과 같을 수 있다: 레거시) */
export interface EnrichmentRef {
  pluginId: string
  source: PluginEnrichSource
}

export interface PluginStructureInfo {
  maxDepth: number
  minMembers: number
  minConfidence: number
  usesSiblings: boolean
  /** 노드 형태 선언 — 보강 provider 의 `targetShape` 와 맞으면 그 보강을 붙일 수 있다. 선언이 없으면 null */
  shape: PluginShape | null
}

export interface PluginCommandInfo {
  id: string
  title: string
}

// ─── 설치된 플러그인·설치 미리보기 ───────────────────────────────────────────

/** 자동 처리 적용 범위 — `folders` + 빈 목록 = 선택한 폴더가 모두 제거되어 자동 처리 중지 */
export type PluginScope = { mode: "all" } | { mode: "folders"; folderIds: number[] }

export interface PluginInfo {
  id: string
  version: string
  displayName: string
  description: string | null
  status: "ok" | "broken" | "incompatible"
  enabled: boolean
  /** 서명 검증 없음 — 항상 true */
  unsigned: true
  /** 매니페스트가 요청한 권한 */
  permissions: PluginPermission[]
  /** 사용자가 승인한 권한 (유효 권한 = permissions ∩ granted) */
  granted: PluginPermission[]
  commands: PluginCommandInfo[]
  providers: PluginProviderInfo[]
  installedAt: number
  workerAvailable: boolean
  /** 자동 처리 적용 범위 (기본 전체) */
  scope: PluginScope
  /** 설치 출처 — bundled = 앱에 동봉된 기본 제공본, user = 사용자가 폴더에서 설치 */
  origin: PluginOrigin
  /** 같은 id 의 동봉본이 있다("기본 제공본으로 되돌리기" 가능) */
  bundledAvailable: boolean
  /** 은퇴한 동봉 플러그인이면 통합된 플러그인 id (동봉 출처 설치본만) — 목록에서 "통합됨" 배지 + [제거] 로 보인다 */
  retiredInto: string | null
  /** 이관 안내 — 은퇴한 플러그인의 연결을 이관받았고 아직 닫지 않았을 때만. 닫기는 `pluginDismissMergeNotice` */
  mergeNotice: PluginMergeNotice | null
  /** 겹칠 때 처리 순서 — 작을수록 먼저, 같으면 id 순 (설정 파일 `order`) */
  order: number
}

/** 이관 직후 1회 안내 — links = 이관된 연결 수(동의하면 복원되는 건수) */
export interface PluginMergeNotice {
  links: number
}

export type PluginOrigin = "bundled" | "user"

/** 동봉 플러그인 한 건 — removed = 사용자가 제거해 다시 설치하지 않는 상태 */
export interface BundledPluginInfo {
  id: string
  version: string
  displayName: string
  installed: boolean
  removed: boolean
}

export interface PluginPreview {
  id: string
  version: string
  displayName: string
  description: string | null
  permissions: PluginPermission[]
  commands: PluginCommandInfo[]
  providers: PluginProviderInfo[]
  unsigned: true
  installed: { version: string; granted: PluginPermission[] } | null
  change: "install" | "upgrade" | "reinstall" | "downgrade"
  addedPermissions: PluginPermission[]
  /** 설치돼 있지 않지만 같은 ID 의 보존 데이터(KV·작업)가 남아 있다 */
  hasKeptData: boolean
}

// ─── 기여 항목 (메뉴·내보내기) ───────────────────────────────────────────────

/** 활성+정상 플러그인의 명령 메뉴 항목 — `when` 은 UI 에서만 평가한다 (보안 경계 아님) */
export interface PluginMenuItem {
  pluginId: string
  commandId: string
  title: string
  when: string | null
}

export interface PluginExportProviderEntry {
  pluginId: string
  providerId: string
  title: string
  fileExtension: string
  assetKinds: string[]
}

export interface PluginContributions {
  menuItems: PluginMenuItem[]
  exportProviders: PluginExportProviderEntry[]
}

// ─── 실행 결과 ───────────────────────────────────────────────────────────────

/** 제어 문자 제거·200자 이하로 정리된 메시지 (없으면 null) */
export interface PluginCommandResult {
  message: string | null
}

export interface RunAllResult {
  started: boolean
}

export interface ExportResult {
  bytesWritten: number
}

export interface PluginTaskCount {
  pluginId: string
  pending: number
  failed: number
}

// ─── 이벤트·오류 ─────────────────────────────────────────────────────────────

export const PLUGIN_CHANGED_EVENT = "plugin://changed"

export type ChangeReason =
  | "installed"
  | "upgraded"
  | "uninstalled"
  | "enabled"
  | "disabled"
  | "autoDisabled"
  | "permissionsChanged"

export interface PluginChanged {
  pluginId: string
  reason: ChangeReason
}

/** 플러그인 전용 오류 코드 — `src-tauri/src/plugin_errors.rs` 의 매핑과 같다 */
export type PluginErrorCode =
  | "plugin_invalid"
  | "plugin_incompatible"
  | "plugin_disabled"
  | "plugin_permission_denied"
  | "plugin_timeout"
  | "plugin_error"
  /** 기본 제공 플러그인을 켜려는데 선언한 권한이 모두 허용되지 않았다 — 동의 Dialog 로 전부 허용한 뒤 다시 켠다. AI 외부 전송용 `consent_required` 와 다르다 */
  | "plugin_consent_required"
  /** 같은 (대상 형태, 원천) 의 보강 provider 를 가진 다른 플러그인이 이미 켜져 있어 켤 수 없다 — 다른 쪽을 먼저 끈다 */
  | "enrichment_conflict"


// ─── 구성 보기 (structure provider) — 명세 §7 ────────────────────────────────

/** 갤러리·트리에서 노드를 가리키는 값 — 숫자 = 구성 노드(DB 로컬 정수, UI 상태에만 둔다), 문자열 = 가상 노드 */
export type StructNodeSel = number | "unclassified" | "review"

export interface StructNodeRef {
  pluginId: string
  providerId: string
  node: StructNodeSel
}

export interface StructTreeInfo {
  pluginId: string
  providerId: string
  /** 번역된 구성 제목 */
  title: string
  /** 번역된 플러그인 이름 (트리 머리 툴팁) */
  pluginName: string
  maxDepth: number
  /** 모두 숨김 폴더 제외 값 */
  classified: number
  unclassified: number
  review: number
  unprocessed: number
  /** 범위(전역·그룹) 집계의 1단 표시 노드 수 — 그룹 안에서 인식된 시리즈 수 */
  rootCount: number
  /** 이 구성의 unclassified 에서 뺀 같은 플러그인의 다른 구성 (선언 순). 비면 제외 없음 */
  excludedBy: StructExcludedBy[]
  /** 이 구성에 붙은(켜짐·정상·원천 권한 허용) 보강 — 비면 보강 없음(동의 전 포함). tmdb 항목이 있으면 트리 포스터·노드 상세 헤더를 쓴다 */
  enrichments: EnrichmentRef[]
}

export interface StructExcludedBy {
  providerId: string
  title: string
}

export interface StructNodeInfo {
  nodeId: number
  title: string
  depth: number
  /** 하위 포함 건수 */
  count: number
  hasChildren: boolean
  /** 다른 노드가 합쳐져 있다 */
  merged: boolean
}

export interface StructChildrenPage {
  items: StructNodeInfo[]
  nextCursor: string | null
}

export interface StructPathEntry {
  nodeId: number
  title: string
}

export interface StructNodePath {
  path: StructPathEntry[]
  count: number
}

export interface StructNodeMatch extends StructNodeInfo {
  path: StructPathEntry[]
}

export interface StructAssetInfo {
  assetId: number
  /** 플러그인이 준 카드 보조 표시 */
  label: string | null
  /** 사용자가 직접 옮긴·제외한 자산 */
  overridden: boolean
  /** 확인 필요 자산의 제안 경로 */
  suggestion: StructPathEntry[] | null
}

export interface StructMergeInfo {
  nodeId: number
  title: string
}

export interface StructChanged {
  pluginId: string
  providerId: string
}

export const STRUCT_CHANGED_EVENT = "plugin://struct-changed"

/** `struct_move_asset` / `struct_accept_suggestion` 한 번에 보낼 수 있는 자산 수 상한 */
export const STRUCT_MAX_ASSETS = 5_000
/** `struct_asset_info` 한 번에 물을 수 있는 자산 수 상한 */
export const STRUCT_ASSET_INFO_MAX = 200

/** 그룹 시리즈 그리드의 카드 한 장 (`struct_group_series`) */
export interface StructSeriesItem {
  pluginId: string
  providerId: string
  nodeId: number
  title: string
  /** 하위 포함 건수 (그룹 범위) */
  count: number
  /** 노드 소속 중 구성 정렬 첫 자산 — 표시 대상이 없으면 null */
  coverAssetId: number | null
  /** tmdb 항목이 있으면 linked 노드의 포스터를 `tmdbNodeMeta` 로 조회하고, 이미지는 그 항목의 pluginId 로 받는다 */
  enrichments: EnrichmentRef[]
}

export interface StructSeriesPage {
  items: StructSeriesItem[]
  /** 합친 목록 위치(`sr1:<n>`) — 불투명 값으로 그대로 되돌려 보낸다 */
  nextCursor: string | null
  total: number
}

/** `struct_group_series` 한 번에 받을 수 있는 카드 수 상한 */
export const STRUCT_SERIES_MAX_LIMIT = 200

/** 구성 보기 command — Tauri 구현은 `ipc-plugin.ts` 래퍼, mock 은 `lib/api/mock-struct.ts` */
export interface StructApi {
  /** `groupId` 가 있으면 그 라이브러리 그룹의 연결 폴더 안 자산만 센 값(없는 그룹 not_found). null·생략 = 전체 */
  structTrees(groupId?: number | null): Promise<StructTreeInfo[]>
  structChildren(pluginId: string, providerId: string, nodeId: number | null, cursor: string | null, limit: number, groupId?: number | null): Promise<StructChildrenPage>
  structNodePath(pluginId: string, providerId: string, nodeId: number, groupId?: number | null): Promise<StructNodePath>
  structFindNodes(pluginId: string, providerId: string, query: string, limit: number): Promise<StructNodeMatch[]>
  structAssetInfo(pluginId: string, providerId: string, assetIds: number[]): Promise<StructAssetInfo[]>
  /** reset = true 면 nodeId 는 무시하고 사용자 수정을 지운다(원래 분류로 되돌리기) */
  structMoveAsset(pluginId: string, providerId: string, assetIds: number[], nodeId: number | null, reset?: boolean): Promise<{ updated: number }>
  structAcceptSuggestion(pluginId: string, providerId: string, assetIds: number[]): Promise<{ updated: number }>
  structMergeNode(pluginId: string, providerId: string, fromNodeId: number, toNodeId: number): Promise<StructNodePath>
  structUnmergeNode(pluginId: string, providerId: string, fromNodeId: number): Promise<void>
  structNodeMerges(pluginId: string, providerId: string, nodeId: number): Promise<StructMergeInfo[]>
  /** 그룹의 모든 구성 트리의 1단 표시 노드를 제목 순(NFC+소문자, 코드포인트)으로 합친 카드 목록. limit 1..=200, 없는 그룹 not_found */
  structGroupSeries(groupId: number, cursor: string | null, limit: number): Promise<StructSeriesPage>
  /** 위 목록의 첫 글자 구간 — `kind` 는 항상 "initial", 파일 이름 정렬의 `search_index` 와 같은 구간 키. Σcount = total */
  structGroupSeriesIndex(groupId: number): Promise<SearchIndex>
  onStructChanged(handler: (change: StructChanged) => void): Promise<() => void>
}

// ─── 플러그인 설정 파일 ──────────────────────────────────────────────────────

export type PluginSettingsIssueKind = "syntax" | "tooLarge" | "notObject" | "notUtf8" | "unreadable"
export interface PluginSettingsIssue {
  kind: PluginSettingsIssueKind
  line: number | null
  column: number | null
}
export interface PluginSettingsStatus {
  declared: boolean
  /** declared 일 때만 — MAMData\plugin-data\<id>\settings.json */
  path: string | null
  exists: boolean
  error: PluginSettingsIssue | null
  unknownKeys: string[]
  invalidKeys: string[]
  /** 비밀 항목 이름 → 값 존재 여부만 (값은 오지 않는다) */
  secrets: Record<string, "set" | "empty">
  modifiedAt: number | null
  changedSinceLastRun: boolean
}
export interface PluginSettingsOpenResult {
  action: "opened" | "revealed"
  path: string
}

// ─── API (래퍼 시그니처 — `ipc-plugin.ts`) ───────────────────────────────────

export interface PluginApi {
  pluginSettingsStatus(pluginId: string): Promise<PluginSettingsStatus>
  pluginOpenSettings(pluginId: string): Promise<PluginSettingsOpenResult>
  pluginList(): Promise<PluginInfo[]>
  pluginInspectDir(dir: string): Promise<PluginPreview>
  pluginInstall(dir: string, expectedId: string, expectedVersion: string, grantedPermissions: PluginPermission[]): Promise<PluginInfo>
  pluginSetEnabled(pluginId: string, enabled: boolean): Promise<PluginInfo>
  pluginSetScope(pluginId: string, scope: PluginScope): Promise<PluginInfo>
  pluginGrantPermissions(pluginId: string, permissions: PluginPermission[]): Promise<PluginInfo>
  pluginUninstall(pluginId: string, keepData: boolean): Promise<void>
  pluginRunCommand(pluginId: string, commandId: string, assetIds: number[]): Promise<PluginCommandResult>
  pluginContributions(): Promise<PluginContributions>
  pluginRunAll(pluginId: string, providerId: string): Promise<RunAllResult>
  pluginExport(pluginId: string, providerId: string, assetIds: number[], destPath: string): Promise<ExportResult>
  pluginTaskCounts(): Promise<PluginTaskCount[]>
  pluginRetryFailed(pluginId: string): Promise<number>
  pluginListBundled(): Promise<BundledPluginInfo[]>
  pluginReinstallBundled(pluginId: string): Promise<PluginInfo>
  pluginDismissMergeNotice(pluginId: string): Promise<PluginInfo>
  pluginCopyBundledSource(pluginId: string, destDir: string): Promise<{ path: string }>
}
