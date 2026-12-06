// Categories: Happy (T-ui-ipc-tmdb-01 wrappers) / Validation (key sets, image URL, error codes) / External (rejection propagates)
import { invoke } from "@tauri-apps/api/core"
import { listen } from "@tauri-apps/api/event"
import { beforeEach, describe, expect, it, vi } from "vitest"
import { errorKey } from "./errors"
import { PLUGIN_PERMISSIONS } from "./ipc-contract-plugin"
import {
  TMDB_CHANGED_EVENT,
  onTmdbChanged,
  tmdbCheckKey,
  tmdbClearCache,
  tmdbNodeDetail,
  tmdbNodeMeta,
  tmdbOpenPage,
  tmdbResetLink,
  tmdbRetryFailed,
  tmdbSearch,
  tmdbSetConsent,
  tmdbSetLink,
  tmdbStatus,
  type TmdbNodeDetail,
  type TmdbNodeMeta,
  type TmdbSearchItem,
  type TmdbStatus,
} from "./ipc-tmdb"
import { pluginImageUrl } from "./media-urls"
import { nodeDetail, nodeMeta, tmdbStatus as statusSample } from "@/test/tmdb"

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }))
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }))

/** 컴파일 타임 완전성: 계약에 필드가 생기면 이 리터럴이 깨진다 (공유 픽스처에 tmdb 표본이 생기면 F2 에서 그 JSON 을 검증한다) */
const STATUS_KEYS: Record<keyof TmdbStatus, true> = { consent: true, key: true, network: true, rateLimitedUntil: true, counts: true, budgetExceeded: true, cache: true }
const META_KEYS: Record<keyof TmdbNodeMeta, true> = {
  nodeId: true, state: true, origin: true, mediaType: true, tmdbId: true, title: true, originalTitle: true, year: true, posterImageId: true, pending: true, season: true,
}
const DETAIL_EXTRA: Record<Exclude<keyof TmdbNodeDetail, keyof TmdbNodeMeta>, true> = {
  overview: true, genres: true, rating: true, voteCount: true, cast: true, seasons: true, episodes: true, stale: true,
}
const SEARCH_ITEM_KEYS: Record<keyof TmdbSearchItem, true> = { tmdbId: true, mediaType: true, title: true, originalTitle: true, year: true, originCountry: true }
const keysOf = (o: object) => Object.keys(o).sort()

beforeEach(() => {
  vi.mocked(invoke).mockReset()
  vi.mocked(listen).mockReset()
})

describe("tmdb ipc wrappers", () => {
  it("T-ui-ipc-tmdb-01 [Happy] every wrapper invokes the exact command with the exact argument names and returns the server value", async () => {
    // Arrange
    vi.mocked(invoke).mockResolvedValue({ ok: true })
    // Act
    await tmdbStatus("p")
    await tmdbSetConsent("p", true)
    await tmdbCheckKey("p")
    await tmdbNodeMeta("p", "tv", [1, 2])
    await tmdbNodeDetail("p", "tv", 7)
    await tmdbSearch("p", "q")
    await tmdbSetLink("p", "tv", 7, { mediaType: "tv", tmdbId: 1399 })
    await tmdbSetLink("p", "tv", 7, null)
    await tmdbResetLink("p", "tv", 7)
    await tmdbClearCache("p")
    await tmdbRetryFailed("p")
    await tmdbOpenPage("p", "tv", 7)
    // Assert
    expect(vi.mocked(invoke).mock.calls).toEqual([
      ["tmdb_status", { pluginId: "p" }],
      ["tmdb_set_consent", { pluginId: "p", given: true }],
      ["tmdb_check_key", { pluginId: "p" }],
      ["tmdb_node_meta", { pluginId: "p", providerId: "tv", nodeIds: [1, 2] }],
      ["tmdb_node_detail", { pluginId: "p", providerId: "tv", nodeId: 7 }],
      ["tmdb_search", { pluginId: "p", query: "q" }],
      ["tmdb_set_link", { pluginId: "p", providerId: "tv", nodeId: 7, target: { mediaType: "tv", tmdbId: 1399 } }],
      ["tmdb_set_link", { pluginId: "p", providerId: "tv", nodeId: 7, target: null }],
      ["tmdb_reset_link", { pluginId: "p", providerId: "tv", nodeId: 7 }],
      ["tmdb_clear_cache", { pluginId: "p" }],
      ["tmdb_retry_failed", { pluginId: "p" }],
      ["tmdb_open_page", { pluginId: "p", providerId: "tv", nodeId: 7 }],
    ])
  })

  it("T-ui-ipc-tmdb-01b [Validation] DTO samples carry exactly the contract key sets; no field can hold an API key", () => {
    // Arrange + Act + Assert
    expect(keysOf(statusSample)).toEqual(keysOf(STATUS_KEYS))
    expect(keysOf(nodeMeta({ nodeId: 1 }))).toEqual(keysOf(META_KEYS))
    expect(keysOf(nodeDetail({ nodeId: 1 }))).toEqual(keysOf({ ...META_KEYS, ...DETAIL_EXTRA }))
    expect(keysOf({ tmdbId: 1, mediaType: "tv", title: "", originalTitle: "", year: null, originCountry: [] } satisfies TmdbSearchItem)).toEqual(keysOf(SEARCH_ITEM_KEYS))
    expect(keysOf(statusSample).concat(keysOf(statusSample.consent), keysOf(statusSample.cache)).some((k) => /key|token|secret/i.test(k) && k !== "key")).toBe(false)
    // key 는 상태 종류(set/empty/…)일 뿐이다
    expect(["set", "empty", "invalidFormat", "rejected"]).toContain(statusSample.key)
  })

  it("T-ui-ipc-tmdb-01c [External] a rejected command propagates the CommandError and the new codes have their own errors.* keys", async () => {
    // Arrange
    const err = { code: "meta_consent_required", message: "m" }
    vi.mocked(invoke).mockRejectedValueOnce(err)
    // Act + Assert
    await expect(tmdbCheckKey("p")).rejects.toBe(err)
    expect(errorKey(err)).toBe("errors.meta_consent_required")
    expect(errorKey({ code: "meta_config", message: "m" })).toBe("errors.meta_config")
  })

  it("T-ui-ipc-tmdb-01d [Happy] tmdb://changed is subscribed by name; the permission is part of the plugin permission list", async () => {
    // Arrange
    vi.mocked(listen).mockResolvedValue(() => undefined)
    const handler = vi.fn()
    // Act
    await onTmdbChanged(handler)
    const cb = vi.mocked(listen).mock.calls[0][1] as (e: { payload: { pluginId: string } }) => void
    cb({ payload: { pluginId: "p" } })
    // Assert
    expect(vi.mocked(listen).mock.calls[0][0]).toBe("tmdb://changed")
    expect(TMDB_CHANGED_EVENT).toBe("tmdb://changed")
    expect(handler).toHaveBeenCalledWith({ pluginId: "p" })
    expect(PLUGIN_PERMISSIONS).toContain("meta.tmdb")
  })
})

describe("plugin image url", () => {
  const id = "0123456789abcdef0123456789abcdef"
  it("T-ui-ipc-tmdb-01e [Happy] builds <scheme>/<plugin>/<image> for the mamplugin scheme", () => {
    // Arrange + Act + Assert (jsdom userAgent 는 windows 가 아니므로 둘 중 하나)
    expect(pluginImageUrl("app.velio.tmdb-mapper", id)).toMatch(/^(http:\/\/mamplugin\.localhost|mamplugin:\/\/localhost)\/app\.velio\.tmdb-mapper\/0123456789abcdef0123456789abcdef$/)
  })

  it("T-ui-ipc-tmdb-01f [Validation] rejects path-like plugin ids and malformed image ids (no request that the server would refuse)", () => {
    expect(() => pluginImageUrl("../x", id)).toThrow(RangeError)
    expect(() => pluginImageUrl("a/b", id)).toThrow(RangeError)
    expect(() => pluginImageUrl("a.b", "ABCDEF0123456789abcdef0123456789")).toThrow(RangeError)
    expect(() => pluginImageUrl("a.b", "short")).toThrow(RangeError)
  })
})
