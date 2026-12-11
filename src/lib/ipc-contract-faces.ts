/**
 * 얼굴 인식 · 인물 묶기 계약 — `docs/requests/2026-11/20261128-224702-face-recognition-person-grouping.md`.
 * 규칙은 `ipc-contract.ts` 와 같다 (snake_case command, camelCase serde, 실패 시 CommandError). Rust 정본: `src-tauri/src/faces/types.rs`,
 * `crates/mam-core/src/faces/query.rs`.
 *
 * 제약 (백엔드 합의):
 *  - 기본 꺼짐. 켜려면 `facesSetNoticeAccepted(true)` 가 먼저여야 한다 (아니면 invalid_input) — 로컬 처리 안내를 확인하는 단계
 *  - 꺼져 있으면 모델 다운로드·작업 등록·인물 처리가 일어나지 않는다. 끄면 대기 작업만 정리하고 데이터는 유지한다
 *  - 얼굴·인물 데이터는 이 PC 에만 있다 — 외부 AI 전송·플러그인 API·로그에 나가지 않는다. 인물 **이름은 검색 색인에도 없다** (필터는 인물 id)
 *  - 일시정지·재개는 기존 `pauseJobs("ai")` / `resumeJobs("ai")` (얼굴 작업은 AI 작업 대기열을 쓴다)
 *  - 얼굴 조각 이미지는 기존 `mamthumb` 프로토콜: `/<assetId>/face-<faceId>` (WebP ~128px)
 */

/** 얼굴 모델 한 개의 준비 상태 (다운로드는 켠 뒤에만 시작한다) */
export interface FaceModelStatus {
  modelId: string
  name: string
  sizeBytes: number
  state: "missing" | "downloading" | "ready" | "failed"
  /** 0..1 (받는 중일 때만) */
  progress: number | null
  /** `offline` | `disk_full` | `hash_mismatch` | `download_failed` */
  errorCode: string | null
}

/** 처리 현황 (`face_task_state` 기준) */
export interface FaceCounts {
  done: number
  /** 대기 + 실행 중 */
  queued: number
  failed: number
  /** 건너뜀 — 오프라인·모델 없음. 조건이 돌아오면 자동으로 다시 대기 */
  skipped: number
  /** 저장된 얼굴 수 / 인물 수 */
  faces: number
  persons: number
}

/** `faces_get_status` */
export interface FacesStatus {
  enabled: boolean
  /** 처음 켤 때의 안내를 확인했는가 — false 이면 켜기를 거부한다 */
  noticeAccepted: boolean
  detector: FaceModelStatus
  embedder: FaceModelStatus
  counts: FaceCounts
  /** AI 작업 종류가 일시정지 상태인가 */
  paused: boolean
  /** 자동 묶기 기준 (코사인 유사도, 0.40–0.70, 0.01 단위, 기본 0.55) — 바꿔도 앞으로 묶는 얼굴에만 적용된다 */
  groupThreshold: number
}

/** 자동 묶기 기준 범위·기본값 (서버와 같은 값) */
export const GROUP_THRESHOLD_MIN = 0.4
export const GROUP_THRESHOLD_MAX = 0.7
export const GROUP_THRESHOLD_STEP = 0.01
export const GROUP_THRESHOLD_DEFAULT = 0.55

/** 인물 목록의 keyset 커서 — 응답의 `nextCursor` 를 그대로 다음 요청에 보낸다 */
export interface PersonCursor {
  assetCount: number
  personId: number
}

export interface PersonRow {
  personId: number
  name: string | null
  /** 대표 얼굴. 조각 URL = mamthumb `/<coverAssetId>/face-<coverFaceId>` */
  coverFaceId: number | null
  coverAssetId: number | null
  faceCount: number
  /** 이 인물이 나온 자산 수 */
  assetCount: number
}

/** `persons_get` 한 항목 — id 로 이름을 찾는다 */
export interface PersonRef {
  personId: number
  name: string | null
}

/** `persons_list` — 자산 수 많은 순 */
export interface PersonPage {
  items: PersonRow[]
  nextCursor: PersonCursor | null
  /** 인물이 없는 얼굴 수 — 첫 페이지(cursor 없음)에서만 채워지고 이후 페이지는 null */
  unassignedFaces: number | null
}

export type FaceAssign = "auto" | "user"

export interface FaceRow {
  faceId: number
  assetId: number
  /** 영상 프레임 시각(ms), 이미지는 null */
  frameMs: number | null
  /** 프레임 기준 0..1 정규화 [x, y, w, h] */
  bbox: [number, number, number, number]
  /** null = 미분류 */
  personId: number | null
  assign: FaceAssign
  quality: number
}

/** `person_faces` — faceId 오름차순 keyset */
export interface FacePage {
  items: FaceRow[]
  /** 다음 요청의 `afterFaceId` (마지막 페이지면 null) */
  nextAfter: number | null
}

/** `asset_faces` 한 항목 (상세 패널 칩) */
export interface AssetFace extends FaceRow {
  personName: string | null
}

/** 편집 결과 — 병합·이동·거부는 대상 인물, 분리는 새로 만든 인물 */
export interface FaceEditResult {
  personId: number | null
  /** 인물 지정이 바뀐 얼굴 수 */
  faces: number
}

/** `person_delete` — 인물만 지운다. 얼굴은 미분류로 돌아간다 */
export interface PersonDeleteResult {
  /** 미분류로 돌아간 얼굴 수 */
  releasedFaces: number
  /** 인물 구성이 바뀌어 다시 색인되는 자산 수 */
  changedAssets: number
}

export interface DeleteAllResult {
  faces: number
  persons: number
}

export type FacesChangeReason = "edit" | "auto" | "delete" | "settings"

/** `faces://progress` — 처리 중일 때만 주기적으로(최대 ~0.2Hz), 값이 바뀐 경우에만 */
export interface FacesProgressPayload {
  counts: FaceCounts
  paused: boolean
}

/** `faces://changed` — 인물·얼굴 목록이 바뀌었다. 목록을 다시 읽는다 */
export interface FacesChangedPayload {
  reason: FacesChangeReason
}

export const FACES_PROGRESS_EVENT = "faces://progress"
export const FACES_CHANGED_EVENT = "faces://changed"

/** 상한 (서버와 같은 값) */
export const MAX_FACE_IDS_PER_CALL = 10_000
export const MAX_PERSON_IDS_PER_CALL = 100
export const MAX_PERSON_NAME_CHARS = 100
/** `SearchFilters.personIds` 상한 */
export const MAX_PERSON_FILTERS = 50

/**
 * 명령 계약 (구현은 프론트 API 래퍼 몫 — 이 인터페이스는 `IpcApi` 에 아직 합치지 않았다).
 * 오류: 없는 인물·얼굴 → not_found, 잘못된 id·이름·개수 → invalid_input, 그 밖 → internal.
 */
export interface FacesApi {
  facesGetStatus(): Promise<FacesStatus> // faces_get_status
  /** faces_set_enabled { enabled, deleteData } — 켜기는 noticeAccepted 필요(없으면 invalid_input). 끌 때 deleteData=true 면 인물 데이터도 모두 지운다. 새 상태를 돌려준다 */
  facesSetEnabled(enabled: boolean, deleteData?: boolean): Promise<FacesStatus>
  facesSetNoticeAccepted(accepted: boolean): Promise<FacesStatus> // faces_set_notice_accepted { accepted }
  /** faces_set_group_threshold { value } — 0.40–0.70 밖이거나 숫자가 아니면 invalid_input. 0.01 단위로 반올림해 저장, 새 상태를 돌려준다 */
  facesSetGroupThreshold(value: number): Promise<FacesStatus>
  facesRetryFailed(): Promise<number> // faces_retry_failed — 다시 대기시킨 자산 수 (켜져 있으면 모델이 없을 때 다운로드도 다시 시작)
  /** persons_list { query?, cursor?, limit? } — query 는 이름 부분 일치, limit 기본 60 (1..200) */
  personsList(query?: string | null, cursor?: PersonCursor | null, limit?: number): Promise<PersonPage>
  /** persons_get { personIds } — 존재하는 인물만(없는 id 는 빠짐, 순서는 personId 오름차순), 0개면 빈 배열, 100개 초과 → invalid_input */
  personsGet(personIds: number[]): Promise<PersonRef[]>
  /** person_faces { personId, afterFaceId?, limit? } — personId null = 미분류 얼굴 */
  personFaces(personId: number | null, afterFaceId?: number | null, limit?: number): Promise<FacePage>
  assetFaces(assetId: number): Promise<AssetFace[]> // asset_faces { assetId } — 최대 500
  personRename(personId: number, name: string | null): Promise<void> // person_rename { personId, name } — null·공백 = 이름 지우기, 100자·제어 문자 불가(invalid_input)
  personsMerge(targetId: number, sourceIds: number[]): Promise<FaceEditResult> // persons_merge { targetId, sourceIds } — 원본 인물은 사라지고 얼굴은 대상으로(user 지정). 대상에 이름이 없으면 원본 이름을 물려받는다
  personDelete(personId: number): Promise<PersonDeleteResult> // person_delete { personId } — 인물만 삭제, 얼굴은 미분류(auto)로 돌아가 다음 자동 묶기 대상. 없으면 not_found. 성공 후 faces://changed { reason: "edit" }
  facesSplit(faceIds: number[]): Promise<FaceEditResult> // faces_split { faceIds } — 새 인물(user 지정)
  facesMove(faceIds: number[], personId: number): Promise<FaceEditResult> // faces_move { faceIds, personId } — 기존 인물로(user 지정). 그 인물의 "아님" 기록은 사라진다
  faceReject(faceIds: number[], personId: number): Promise<FaceEditResult> // face_reject { faceIds, personId } — 그 인물에서 빼 미분류로, 자동 묶기가 다시 넣지 않는다
  facesDeleteAll(): Promise<DeleteAllResult> // faces_delete_all — 얼굴·인물·벡터·조각 삭제 + 끄기 (원본·이전 백업은 그대로)
  onFacesProgress(handler: (p: FacesProgressPayload) => void): Promise<() => void> // event faces://progress
  onFacesChanged(handler: (p: FacesChangedPayload) => void): Promise<() => void> // event faces://changed
}
