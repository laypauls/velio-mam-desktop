// Categories: Happy (T-ui-ipc-subdel-01 command name/args, 03 mock removes) / Business rule (T-ui-ipc-subdel-02 mock busy, 04 idempotent) / External (T-ui-ipc-subdel-05 reject propagates)
import { invoke } from "@tauri-apps/api/core"
import { beforeEach, describe, expect, it, vi } from "vitest"
import { createMockApi } from "@/lib/api/mock"
import { createTauriApi } from "@/lib/api/tauri"
import { deleteSubtitle } from "./ipc"

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }))
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }))

beforeEach(() => vi.mocked(invoke).mockReset())

/** 자막 단계를 대기시킨 mock — `flush` 로 예약된 상태 전이를 끝까지 진행한다 */
async function withSubtitle() {
  const timers: (() => void)[] = []
  const api = createMockApi({ count: 30, ai: { schedule: (fn) => void timers.push(fn) } })
  // 이미지는 자막 대상이 아니다 — 대기열에 stt 가 올라간 첫 자산을 쓴다
  await api.generateSubtitlesAll()
  let id = 0
  for (let i = 1; i <= 30 && id === 0; i++) {
    if ((await api.getAssetAi(i)).status.some((s) => s.kind === "stt" && s.state === "queued")) id = i
  }
  expect(id).toBeGreaterThan(0)
  return { api, id, flush: () => timers.splice(0).forEach((fn) => fn()) }
}

describe("delete_subtitle", () => {
  it("T-ui-ipc-subdel-01 [Happy] wrapper and Tauri api invoke delete_subtitle { assetId } and return DeleteSubtitleResult", async () => {
    // Arrange
    vi.mocked(invoke).mockResolvedValue({ deleted: true })
    // Act
    const direct = await deleteSubtitle(7)
    const viaApi = await createTauriApi().deleteSubtitle(7)
    // Assert
    expect(vi.mocked(invoke).mock.calls).toEqual([["delete_subtitle", { assetId: 7 }], ["delete_subtitle", { assetId: 7 }]])
    expect(direct).toEqual({ deleted: true })
    expect(viaApi).toEqual({ deleted: true })
  })

  it("T-ui-ipc-subdel-02 [Business rule] mock rejects with ai_busy while the stt step is queued", async () => {
    // Arrange
    const { api, id } = await withSubtitle()
    // Act / Assert
    await expect(api.deleteSubtitle(id)).rejects.toMatchObject({ code: "ai_busy" })
  })

  it("T-ui-ipc-subdel-03 [Happy] mock removes the transcript and marks stt skipped/user_deleted", async () => {
    // Arrange
    const { api, id, flush } = await withSubtitle()
    flush()
    expect((await api.getAssetAi(id)).transcript).not.toBeNull()
    // Act
    const res = await api.deleteSubtitle(id)
    // Assert
    expect(res).toEqual({ deleted: true })
    const after = await api.getAssetAi(id)
    expect(after.transcript).toBeNull()
    expect(after.status.find((s) => s.kind === "stt")).toMatchObject({ state: "skipped", errorCode: "user_deleted" })
  })

  it("T-ui-ipc-subdel-04 [Business rule] mock is idempotent: nothing to delete returns deleted=false", async () => {
    // Arrange
    const api = createMockApi({ count: 10 })
    // Act / Assert
    expect(await api.deleteSubtitle(2)).toEqual({ deleted: false })
  })

  it("T-ui-ipc-subdel-05 [External] a rejected command propagates", async () => {
    // Arrange
    vi.mocked(invoke).mockRejectedValueOnce({ code: "not_found", message: "no asset" })
    // Act / Assert
    await expect(deleteSubtitle(999)).rejects.toMatchObject({ code: "not_found" })
  })
})
