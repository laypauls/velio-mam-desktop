import {
  GROUP_THRESHOLD_DEFAULT,
  GROUP_THRESHOLD_MAX,
  GROUP_THRESHOLD_MIN,
  MAX_FACE_IDS_PER_CALL,
  MAX_PERSON_IDS_PER_CALL,
  MAX_PERSON_NAME_CHARS,
  type AssetFace,
  type FaceCounts,
  type FaceModelStatus,
  type FaceRow,
  type FacesApi,
  type FacesChangeReason,
  type FacesChangedPayload,
  type FacesProgressPayload,
  type FacesStatus,
  type PersonRow,
} from "@/lib/ipc-contract-faces"
import type { MockCtx } from "./mock-ctx"
import { cmdError } from "./mock-search"

/** 시드 인물 — 얼굴은 자산 1.. 번호를 돌려 가며 만든다 */
export interface MockPersonSeed {
  name: string | null
  faces: number
  /** 이 인물의 얼굴이 놓일 자산 id (기본: 1..faces 순환) */
  assetIds?: number[]
}

export interface MockFacesOptions {
  enabled?: boolean
  noticeAccepted?: boolean
  persons?: MockPersonSeed[]
  /** 미분류 얼굴 수 */
  unassigned?: number
  failed?: number
  /** 모델이 아직 없는 상태 */
  modelsMissing?: boolean
}

const MODEL = (modelId: string, name: string, sizeBytes: number, ready: boolean): FaceModelStatus => ({
  modelId,
  name,
  sizeBytes,
  state: ready ? "ready" : "missing",
  progress: null,
  errorCode: null,
})

interface PersonRec {
  name: string | null
}

const hasControl = (s: string) => [...s].some((c) => c.charCodeAt(0) < 32 || c.charCodeAt(0) === 127)

/**
 * 얼굴 인식 mock — 메모리 저장. 서버 규칙을 재현한다: 켜기는 안내 확인 후에만(아니면 invalid_input), 이름 100자·제어 문자 불가,
 * 병합은 원본 인물 삭제 + 대상에 이름 상속, 분리는 새 인물, 이동은 기존 인물, "이 사람 아님"은 미분류로, 상한 초과는 invalid_input.
 * `aiPaused` 는 AI 작업 종류의 일시정지 여부(작업 mock 과 공유).
 */
export function createMockFaces({ wait, opts }: MockCtx, aiPaused: () => Promise<boolean>): FacesApi {
  const o = opts.faces ?? {}
  let enabled = o.enabled ?? false
  let noticeAccepted = o.noticeAccepted ?? enabled
  let failed = o.failed ?? 0
  let groupThreshold = GROUP_THRESHOLD_DEFAULT
  const persons = new Map<number, PersonRec>()
  const faces: FaceRow[] = []
  const rejects = new Set<string>()
  let nextPerson = 1
  let nextFace = 1
  const progressHandlers = new Set<(p: FacesProgressPayload) => void>()
  const changedHandlers = new Set<(p: FacesChangedPayload) => void>()

  // 얼굴 분석은 이미지만 대상 — frameMs 는 항상 null
  const addFace = (assetId: number, personId: number | null, assign: FaceRow["assign"] = "auto") => {
    faces.push({ faceId: nextFace++, assetId, frameMs: null, bbox: [0.25, 0.25, 0.4, 0.4], personId, assign, quality: 0.9 })
  }
  for (const p of o.persons ?? []) {
    const id = nextPerson++
    persons.set(id, { name: p.name })
    for (let i = 0; i < p.faces; i++) addFace(p.assetIds ? p.assetIds[i % p.assetIds.length] : (i % 1000) + 1, id)
  }
  for (let i = 0; i < (o.unassigned ?? 0); i++) addFace((i % 1000) + 1, null)

  const counts = (): FaceCounts => ({ done: 0, queued: 0, failed, skipped: 0, faces: faces.length, persons: persons.size })
  const emitChanged = (reason: FacesChangeReason) => {
    for (const h of [...changedHandlers]) h({ reason })
  }
  const status = async (): Promise<FacesStatus> => ({
    enabled,
    noticeAccepted,
    detector: MODEL("yunet", "YuNet", 229_738, !o.modelsMissing),
    embedder: MODEL("sface", "SFace", 38_696_353, !o.modelsMissing),
    counts: counts(),
    paused: await aiPaused(),
    groupThreshold,
  })

  const row = (id: number): PersonRow => {
    const mine = faces.filter((f) => f.personId === id)
    return {
      personId: id,
      name: persons.get(id)?.name ?? null,
      coverFaceId: mine[0]?.faceId ?? null,
      coverAssetId: mine[0]?.assetId ?? null,
      faceCount: mine.length,
      assetCount: new Set(mine.map((f) => f.assetId)).size,
    }
  }
  const person = (id: number) => {
    if (!persons.has(id)) throw cmdError("not_found", "person not found")
    return id
  }
  const pick = (faceIds: number[]): FaceRow[] => {
    if (faceIds.length === 0 || faceIds.length > MAX_FACE_IDS_PER_CALL) throw cmdError("invalid_input", "faceIds")
    const set = new Set(faceIds)
    const found = faces.filter((f) => set.has(f.faceId))
    if (found.length !== set.size) throw cmdError("not_found", "face not found")
    return found
  }
  const dropEmpty = () => {
    for (const id of [...persons.keys()]) if (!faces.some((f) => f.personId === id)) persons.delete(id)
  }

  return {
    facesGetStatus: async () => (await wait(), status()),
    facesSetEnabled: async (next, deleteData) => {
      await wait()
      if (next && !noticeAccepted) throw cmdError("invalid_input", "notice not accepted")
      enabled = next
      if (!next && deleteData) {
        faces.length = 0
        persons.clear()
        rejects.clear()
      }
      emitChanged("settings")
      return status()
    },
    facesSetNoticeAccepted: async (accepted) => {
      await wait()
      noticeAccepted = accepted
      return status()
    },
    facesSetGroupThreshold: async (value) => {
      await wait()
      if (!Number.isFinite(value) || value < GROUP_THRESHOLD_MIN || value > GROUP_THRESHOLD_MAX) throw cmdError("invalid_input", "value")
      groupThreshold = Math.round(value * 100) / 100
      return status()
    },
    facesRetryFailed: async () => {
      await wait()
      const n = failed
      failed = 0
      return n
    },
    personsList: async (query, cursor, limit = 60) => {
      await wait()
      if (limit < 1 || limit > 200) throw cmdError("invalid_input", "limit")
      const needle = query?.trim().toLowerCase() ?? ""
      const rows = [...persons.keys()]
        .map(row)
        .filter((r) => r.faceCount > 0 && (needle === "" || (r.name ?? "").toLowerCase().includes(needle)))
        .sort((a, b) => b.assetCount - a.assetCount || a.personId - b.personId)
      const start = cursor
        ? rows.findIndex((r) => r.assetCount < cursor.assetCount || (r.assetCount === cursor.assetCount && r.personId > cursor.personId))
        : 0
      const rest = start < 0 ? [] : rows.slice(start)
      const items = rest.slice(0, limit)
      const last = items[items.length - 1]
      return {
        items,
        nextCursor: rest.length > limit && last ? { assetCount: last.assetCount, personId: last.personId } : null,
        unassignedFaces: cursor ? null : faces.filter((f) => f.personId === null).length,
      }
    },
    personFaces: async (personId, afterFaceId, limit = 60) => {
      await wait()
      if (limit < 1 || limit > 500) throw cmdError("invalid_input", "limit")
      if (personId !== null) person(personId)
      const rest = faces.filter((f) => f.personId === personId && f.faceId > (afterFaceId ?? 0))
      const items = rest.slice(0, limit)
      return { items, nextAfter: rest.length > limit ? items[items.length - 1].faceId : null }
    },
    personsGet: async (personIds) => {
      await wait()
      if (personIds.length > MAX_PERSON_IDS_PER_CALL) throw cmdError("invalid_input", "personIds")
      return [...new Set(personIds)]
        .filter((id) => id > 0 && persons.has(id))
        .sort((a, b) => a - b)
        .map((personId) => ({ personId, name: persons.get(personId)?.name ?? null }))
    },
    assetFaces: async (assetId) => {
      await wait()
      return faces
        .filter((f) => f.assetId === assetId)
        .map<AssetFace>((f) => ({ ...f, personName: f.personId === null ? null : (persons.get(f.personId)?.name ?? null) }))
    },
    personRename: async (personId, name) => {
      await wait()
      person(personId)
      const trimmed = name?.trim() ?? ""
      if ([...trimmed].length > MAX_PERSON_NAME_CHARS || hasControl(trimmed)) throw cmdError("invalid_input", "name")
      persons.get(personId)!.name = trimmed === "" ? null : trimmed
      emitChanged("edit")
    },
    personsMerge: async (targetId, sourceIds) => {
      await wait()
      person(targetId)
      if (sourceIds.length === 0 || sourceIds.length > MAX_PERSON_IDS_PER_CALL || sourceIds.includes(targetId)) throw cmdError("invalid_input", "sourceIds")
      sourceIds.forEach(person)
      const target = persons.get(targetId)!
      let moved = 0
      for (const f of faces) {
        if (f.personId !== null && sourceIds.includes(f.personId)) {
          f.personId = targetId
          f.assign = "user"
          moved++
        }
      }
      if (target.name === null) target.name = sourceIds.map((s) => persons.get(s)?.name).find((n) => n != null) ?? null
      for (const s of sourceIds) persons.delete(s)
      emitChanged("edit")
      return { personId: targetId, faces: moved }
    },
    personDelete: async (personId) => {
      await wait()
      person(personId)
      const mine = faces.filter((f) => f.personId === personId)
      for (const f of mine) Object.assign(f, { personId: null, assign: "auto" })
      for (const key of [...rejects]) if (key.endsWith(`:${personId}`)) rejects.delete(key)
      persons.delete(personId)
      emitChanged("edit")
      return { releasedFaces: mine.length, changedAssets: new Set(mine.map((f) => f.assetId)).size }
    },
    facesSplit: async (faceIds) => {
      await wait()
      const found = pick(faceIds)
      const id = nextPerson++
      persons.set(id, { name: null })
      for (const f of found) Object.assign(f, { personId: id, assign: "user" })
      dropEmpty()
      emitChanged("edit")
      return { personId: id, faces: found.length }
    },
    facesMove: async (faceIds, personId) => {
      await wait()
      person(personId)
      const found = pick(faceIds)
      for (const f of found) {
        Object.assign(f, { personId, assign: "user" })
        rejects.delete(`${f.faceId}:${personId}`)
      }
      dropEmpty()
      emitChanged("edit")
      return { personId, faces: found.length }
    },
    faceReject: async (faceIds, personId) => {
      await wait()
      person(personId)
      const found = pick(faceIds).filter((f) => f.personId === personId)
      for (const f of found) {
        Object.assign(f, { personId: null, assign: "user" })
        rejects.add(`${f.faceId}:${personId}`)
      }
      dropEmpty()
      emitChanged("edit")
      return { personId, faces: found.length }
    },
    facesDeleteAll: async () => {
      await wait()
      const result = { faces: faces.length, persons: persons.size }
      faces.length = 0
      persons.clear()
      rejects.clear()
      enabled = false
      emitChanged("delete")
      return result
    },
    onFacesProgress: async (handler) => {
      progressHandlers.add(handler)
      return () => void progressHandlers.delete(handler)
    },
    onFacesChanged: async (handler) => {
      changedHandlers.add(handler)
      return () => void changedHandlers.delete(handler)
    },
  }
}
