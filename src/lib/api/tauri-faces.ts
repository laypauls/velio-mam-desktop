import { listen } from "@tauri-apps/api/event"
import {
  FACES_CHANGED_EVENT,
  FACES_PROGRESS_EVENT,
  type FacesApi,
  type FacesChangedPayload,
  type FacesProgressPayload,
} from "@/lib/ipc-contract-faces"

type Call = <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>

/** 얼굴 인식 command 구현 — command 이름은 snake_case, 인자 키는 camelCase (`ipc-contract-faces.ts`). */
export function createTauriFaces(call: Call): FacesApi {
  return {
    facesGetStatus: () => call("faces_get_status"),
    facesSetEnabled: (enabled, deleteData) => call("faces_set_enabled", { enabled, deleteData }),
    facesSetNoticeAccepted: (accepted) => call("faces_set_notice_accepted", { accepted }),
    facesSetGroupThreshold: (value) => call("faces_set_group_threshold", { value }),
    facesRetryFailed: () => call("faces_retry_failed"),
    personsList: (query, cursor, limit) => call("persons_list", { query, cursor, limit }),
    personFaces: (personId, afterFaceId, limit) => call("person_faces", { personId, afterFaceId, limit }),
    assetFaces: (assetId) => call("asset_faces", { assetId }),
    personsGet: (personIds) => call("persons_get", { personIds }),
    personRename: (personId, name) => call("person_rename", { personId, name }),
    personsMerge: (targetId, sourceIds) => call("persons_merge", { targetId, sourceIds }),
    personDelete: (personId) => call("person_delete", { personId }),
    facesSplit: (faceIds) => call("faces_split", { faceIds }),
    facesMove: (faceIds, personId) => call("faces_move", { faceIds, personId }),
    faceReject: (faceIds, personId) => call("face_reject", { faceIds, personId }),
    facesDeleteAll: () => call("faces_delete_all"),
    onFacesProgress: (handler) => listen<FacesProgressPayload>(FACES_PROGRESS_EVENT, (e) => handler(e.payload)),
    onFacesChanged: (handler) => listen<FacesChangedPayload>(FACES_CHANGED_EVENT, (e) => handler(e.payload)),
  }
}
