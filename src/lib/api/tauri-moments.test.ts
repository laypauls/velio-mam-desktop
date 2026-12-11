// Categories: Happy (T-ui-ipc-moment-01 command names + arg keys) / External (T-ui-ipc-moment-02 errors pass through)
import { beforeEach, describe, expect, it, vi } from "vitest"
import { DEFAULT_FILTERS } from "@/stores/search"
import { createTauriMoments } from "./tauri-moments"

const call = vi.fn()
beforeEach(() => call.mockReset().mockResolvedValue(undefined))

describe("tauri moments wrapper", () => {
  it("T-ui-ipc-moment-01 [Happy] searchMoments/momentCoverage send {req}, exportSubtitle sends {assetId, format, path} to snake_case commands", async () => {
    // Arrange
    const api = createTauriMoments(call)
    const scope = { media: "video" as const, excludedFolderIds: [2] }
    const req = { query: "예산", scope, filters: DEFAULT_FILTERS, sort: "relevance" as const, limit: 30 }
    // Act
    await api.searchMoments(req)
    await api.momentCoverage({ scope, filters: DEFAULT_FILTERS })
    await api.exportSubtitle(7, "vtt", "D:\\out\\a.ko.vtt")
    // Assert
    expect(call.mock.calls).toEqual([
      ["search_moments", { req }],
      ["moment_coverage", { req: { scope, filters: DEFAULT_FILTERS } }],
      ["export_subtitle", { assetId: 7, format: "vtt", path: "D:\\out\\a.ko.vtt" }],
    ])
  })

  it("T-ui-ipc-moment-02 [External] a rejected command surfaces the same CommandError (invalid_input / index_not_ready / io)", async () => {
    // Arrange
    const api = createTauriMoments(call)
    const errors = [
      { code: "invalid_input", message: "stale cursor" },
      { code: "index_not_ready", message: "not ready" },
      { code: "io", message: "denied" },
    ]
    call.mockRejectedValueOnce(errors[0]).mockRejectedValueOnce(errors[1]).mockRejectedValueOnce(errors[2])
    const scope = { media: "all" as const, excludedFolderIds: [] }
    // Act
    const results = await Promise.allSettled([
      api.searchMoments({ query: "x", scope, filters: DEFAULT_FILTERS, sort: "relevance", limit: 1, cursor: "m1.0.x.30" }),
      api.momentCoverage({ scope, filters: DEFAULT_FILTERS }),
      api.exportSubtitle(1, "srt", "D:\\a.srt"),
    ])
    // Assert
    expect(results.map((r) => (r.status === "rejected" ? r.reason : null))).toEqual(errors)
  })
})
