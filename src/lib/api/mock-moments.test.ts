// Categories: Happy (T-ui-ipc-moment-03 mock page shape = Rust type) / Validation (T-ui-ipc-moment-04 request rules, stale cursor, export rules)
import { describe, expect, it } from "vitest"
import { rejection } from "@/test/ai-helpers"
import { momentReq, sceneFixture } from "@/test/scenes"
import { DEFAULT_FILTERS } from "@/stores/search"
import { highlightRanges } from "./mock-moments"

describe("mock moments api", () => {
  it("T-ui-ipc-moment-03 [Happy] the page has exactly the Rust MomentPage keys; hits group by file with UTF-16 highlights; hybrid adds degraded", async () => {
    // Arrange
    const { api, video } = await sceneFixture()
    // Act
    const page = await api.searchMoments(momentReq())
    const hybrid = await api.searchMoments(momentReq({ mode: "hybrid" }))
    // Assert
    expect(Object.keys(page).sort()).toEqual(["assets", "items", "nextCursor", "tookMs", "total", "totalFiles", "totalIsCapped"])
    expect(page.total).toBe(6)
    expect(page.totalFiles).toBe(3)
    expect(page.assets[0].assetId).toBe(video[0]) // 일치 4건 → 관련도 1위
    expect(page.items.slice(0, 4).map((h) => h.startMs)).toEqual([192_000, 2_465_000, 3_520_000, 3_600_000])
    const hit = page.items[0]
    expect(Object.keys(hit).sort()).toEqual(["assetId", "endMs", "highlights", "source", "startMs", "text"])
    expect(hit.source).toBe("subtitle")
    expect(hit.highlights.map(([a, b]) => hit.text?.slice(a, b))).toEqual(["예산"])
    expect(hybrid.degraded).toBe(true)
    expect(highlightRanges("ab 😀 AB", ["ab"])).toEqual([[0, 2], [6, 8]])
  })

  it("T-ui-ipc-moment-04 [Validation] empty query, mediaTypes/folder, limit, moment length and stale cursors are invalid_input; not-ready is index_not_ready", async () => {
    // Arrange
    const { api } = await sceneFixture()
    const notReady = (await sceneFixture({ notReady: true })).api
    const paged = await api.searchMoments(momentReq({ limit: 1 }))
    // Act + Assert: 검증
    for (const bad of [
      momentReq({ query: "   " }),
      momentReq({ limit: 0 }),
      momentReq({ limit: 101 }),
      momentReq({ filters: { ...DEFAULT_FILTERS, mediaTypes: ["video"] } }),
      momentReq({ filters: { ...DEFAULT_FILTERS, folder: { folderId: 1, relPath: null, recursive: true } } }),
      momentReq({ momentMinMs: 5000, momentMaxMs: 1000 }),
      momentReq({ cursor: "garbage" }),
    ]) {
      expect(await rejection(api.searchMoments(bad))).toMatchObject({ code: "invalid_input" })
    }
    // 커서는 질의가 바뀌면 낡은 커서
    expect(paged.nextCursor).not.toBeNull()
    expect(await rejection(api.searchMoments(momentReq({ query: "삭감", limit: 1, cursor: paged.nextCursor })))).toMatchObject({ code: "invalid_input" })
    expect((await api.searchMoments(momentReq({ limit: 1, cursor: paged.nextCursor }))).items.length).toBeGreaterThan(0)
    expect(await rejection(notReady.searchMoments(momentReq()))).toMatchObject({ code: "index_not_ready" })
  })

  it("T-ui-ipc-moment-04b [Business rule] scope filters media (audio only), excluded folders and the moment length bounds; coverage counts subtitled assets in scope", async () => {
    // Arrange
    const { api, audio } = await sceneFixture()
    // Act
    const audioOnly = await api.searchMoments(momentReq({ scope: { media: "audio", excludedFolderIds: [] } }))
    const long = await api.searchMoments(momentReq({ momentMinMs: 26_000 }))
    const coverage = await api.momentCoverage({ scope: { media: "all", excludedFolderIds: [] }, filters: DEFAULT_FILTERS })
    // Assert
    expect(audioOnly.items.map((h) => h.assetId)).toEqual([audio])
    expect(long.items.map((h) => h.startMs)).toEqual([192_000, 3_520_000])
    expect(coverage.subtitled).toBe(3)
    expect(coverage.total).toBeGreaterThan(coverage.subtitled)
  })

  it("T-ui-ipc-moment-04c [Validation] exportSubtitle: extension must match the format, no transcript is not_found, a managed-folder path is flagged and an existing file there is rejected", async () => {
    // Arrange
    const { api, video, seeds } = await sceneFixture({ managedPrefixes: ["D:\\media\\"], existingFiles: ["D:\\media\\a.ko.srt"] })
    const withoutTranscript = Array.from({ length: 60 }, (_, i) => i + 1).find((id) => !seeds.some((x) => x.assetId === id)) ?? 1
    // Act + Assert
    expect(await api.exportSubtitle(video[0], "srt", "E:\\out\\a.ko.srt")).toMatchObject({ insideManagedFolder: false })
    expect(await api.exportSubtitle(video[0], "vtt", "D:\\media\\a.ko.vtt")).toMatchObject({ insideManagedFolder: true })
    expect(await rejection(api.exportSubtitle(video[0], "srt", "D:\\media\\a.ko.srt"))).toMatchObject({ code: "invalid_input" })
    expect(await rejection(api.exportSubtitle(video[0], "srt", "E:\\out\\a.ko.vtt"))).toMatchObject({ code: "invalid_input" })
    expect(await rejection(api.exportSubtitle(video[0], "srt", "relative.srt"))).toMatchObject({ code: "invalid_input" })
    expect(await rejection(api.exportSubtitle(withoutTranscript, "srt", "E:\\a.srt"))).toMatchObject({ code: "not_found" })
  })

  it("T-ui-ipc-moment-04d [Validation] the mock rejects the app data folder and the managed collision with the exact backend messages", async () => {
    // Arrange
    const { api, video } = await sceneFixture({ managedPrefixes: ["D:\\media\\"], existingFiles: ["D:\\media\\a.srt"], protectedPrefixes: ["C:\\MAMData\\"] })
    // Act + Assert
    expect(await rejection(api.exportSubtitle(video[0], "srt", "C:\\MAMData\\a.srt"))).toEqual({ code: "invalid_input", message: "destPath is inside the app data folder" })
    expect(await rejection(api.exportSubtitle(video[0], "srt", "D:\\media\\a.srt"))).toEqual({ code: "invalid_input", message: "exists_in_managed_folder" })
  })

  it("T-ui-ipc-moment-04e [Validation] recent-search settings: entries must be non-blank, <= 500 chars, NUL-free, at most 8", async () => {
    // Arrange
    const { api } = await sceneFixture()
    // Act + Assert
    for (const bad of [["x".repeat(501)], ["a\u0000b"], ["  "]]) {
      expect(await rejection(api.updateSettings({ sceneRecentSearches: bad }))).toMatchObject({ code: "invalid_input" })
    }
    expect((await api.updateSettings({ sceneRecentSearches: ["x".repeat(500)] })).sceneRecentSearches).toHaveLength(1)
  })
})
