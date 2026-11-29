// Categories: Happy (T-ui-ipc-faces-01 command names + arg keys, 02 events) / Boundary (T-ui-ipc-faces-03 face url)
import { beforeEach, describe, expect, it, vi } from "vitest"
import { FACES_CHANGED_EVENT, FACES_PROGRESS_EVENT } from "@/lib/ipc-contract-faces"
import { createTauriFaces } from "./tauri-faces"
import { createProtocolUrls } from "./urls"

const listen = vi.fn()
vi.mock("@tauri-apps/api/event", () => ({ listen: (...a: unknown[]) => listen(...a) }))

const call = vi.fn()
beforeEach(() => {
  call.mockReset().mockResolvedValue(undefined)
  listen.mockReset().mockResolvedValue(() => undefined)
})

describe("tauri faces wrapper", () => {
  it("T-ui-ipc-faces-01 [Happy] every API method calls its snake_case command with camelCase args", async () => {
    // Arrange
    const api = createTauriFaces(call)
    // Act
    await api.facesGetStatus()
    await api.facesSetEnabled(false, true)
    await api.facesSetNoticeAccepted(true)
    await api.facesSetGroupThreshold(0.6)
    await api.facesRetryFailed()
    await api.personsList("홍", { assetCount: 5, personId: 7 }, 60)
    await api.personFaces(null, 10, 120)
    await api.assetFaces(3)
    await api.personsGet([2, 1])
    await api.personRename(1, null)
    await api.personsMerge(1, [2, 3])
    await api.personDelete(7)
    await api.facesSplit([4, 5])
    await api.facesMove([4], 2)
    await api.faceReject([4], 2)
    await api.facesDeleteAll()
    // Assert
    expect(call.mock.calls).toEqual([
      ["faces_get_status"],
      ["faces_set_enabled", { enabled: false, deleteData: true }],
      ["faces_set_notice_accepted", { accepted: true }],
      ["faces_set_group_threshold", { value: 0.6 }],
      ["faces_retry_failed"],
      ["persons_list", { query: "홍", cursor: { assetCount: 5, personId: 7 }, limit: 60 }],
      ["person_faces", { personId: null, afterFaceId: 10, limit: 120 }],
      ["asset_faces", { assetId: 3 }],
      ["persons_get", { personIds: [2, 1] }],
      ["person_rename", { personId: 1, name: null }],
      ["persons_merge", { targetId: 1, sourceIds: [2, 3] }],
      ["person_delete", { personId: 7 }],
      ["faces_split", { faceIds: [4, 5] }],
      ["faces_move", { faceIds: [4], personId: 2 }],
      ["face_reject", { faceIds: [4], personId: 2 }],
      ["faces_delete_all"],
    ])
  })

  it("T-ui-ipc-faces-02 [Happy] event subscriptions use the contract event names and unwrap the payload", async () => {
    // Arrange
    const api = createTauriFaces(call)
    const onProgress = vi.fn()
    const onChanged = vi.fn()
    // Act
    await api.onFacesProgress(onProgress)
    await api.onFacesChanged(onChanged)
    // Assert
    expect(listen.mock.calls.map((c) => c[0])).toEqual([FACES_PROGRESS_EVENT, FACES_CHANGED_EVENT])
    listen.mock.calls[1][1]({ payload: { reason: "edit" } })
    expect(onChanged).toHaveBeenCalledWith({ reason: "edit" })
  })

  it("T-ui-ipc-faces-03 [Boundary] the face crop URL follows the thumbnail protocol on Windows and elsewhere", () => {
    expect(createProtocolUrls(true).faceUrl(5, 9)).toBe("http://mamthumb.localhost/5/face-9")
    expect(createProtocolUrls(false).faceUrl(5, 9)).toBe("mamthumb://localhost/5/face-9")
  })
})
