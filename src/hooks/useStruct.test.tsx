// Categories: Happy (T-ui-structsync-01 struct-changed, 02 plugin-changed, 04 batch) / Business rule (03 hidden-folder & scope invalidation, 05 current-view search marking) / Boundary (04b chunking) / External (04c batch rejection)
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { act, render, renderHook, screen, waitFor } from "@testing-library/react"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import type { ReactNode } from "react"
import "@/i18n"
import { ApiProvider } from "@/lib/api"
import { createMockApi } from "@/lib/api/mock"
import { MOCK_STRUCT_PLUGIN } from "@/lib/api/mock-struct"
import type { PluginChanged } from "@/lib/ipc-plugin"
import { resetAllStores, useSearchStore } from "@/stores"
import { AssetInfoBatcher } from "./structAssetBatch"
import { qk } from "./keys"
import { useSetFolderHidden } from "./useFolderAdmin"
import { useStructAssetInfo, useStructSync, useStructTrees } from "./useStruct"

let pluginChanged: ((c: PluginChanged) => void) | null = null
vi.mock("@/lib/ipc-plugin", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/ipc-plugin")>()),
  onPluginChanged: vi.fn((h: (c: PluginChanged) => void) => {
    pluginChanged = h
    return Promise.resolve(() => undefined)
  }),
}))

const P = MOCK_STRUCT_PLUGIN

function harness() {
  resetAllStores()
  const api = createMockApi({ count: 400, seed: 3 })
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>
      <ApiProvider api={api}>{children}</ApiProvider>
    </QueryClientProvider>
  )
  return { api, client, wrapper }
}

function Sync() {
  useStructSync()
  const trees = useStructTrees()
  return <p data-testid="n">{trees.data?.length ?? -1}</p>
}

beforeEach(() => {
  pluginChanged = null
})
afterEach(() => vi.restoreAllMocks())

describe("structure sync", () => {
  it("T-ui-structsync-01 [Happy] plugin://struct-changed refetches the tree list (an edit through the api emits it)", async () => {
    // Arrange
    const { api, wrapper } = harness()
    const spy = vi.spyOn(api, "structTrees")
    render(<Sync />, { wrapper })
    await waitFor(() => expect(screen.getByTestId("n")).toHaveTextContent("2"))
    await waitFor(() => expect(pluginChanged).not.toBeNull())
    const before = spy.mock.calls.length
    // Act
    await act(async () => {
      await api.structMoveAsset(P, "tv", [10], null)
    })
    // Assert
    await waitFor(() => expect(spy.mock.calls.length).toBeGreaterThan(before))
  })

  it("T-ui-structsync-02 [Happy] plugin://changed invalidates every structure query (install / enable / permission changes alter the tree list)", async () => {
    const { api, wrapper } = harness()
    const spy = vi.spyOn(api, "structTrees")
    render(<Sync />, { wrapper })
    await waitFor(() => expect(screen.getByTestId("n")).toHaveTextContent("2"))
    await waitFor(() => expect(pluginChanged).not.toBeNull())
    const before = spy.mock.calls.length
    // Act
    act(() => pluginChanged?.({ pluginId: P, reason: "enabled" }))
    // Assert
    await waitFor(() => expect(spy.mock.calls.length).toBeGreaterThan(before))
  })

  it("T-ui-structsync-03 [Business rule] hiding a managed folder invalidates qk.struct.all (tree(p,v) is the prefix of that structure's queries)", async () => {
    const { client, wrapper } = harness()
    const invalidate = vi.spyOn(client, "invalidateQueries")
    const { result } = renderHook(() => useSetFolderHidden(), { wrapper })
    // Act
    await act(async () => {
      await result.current.mutateAsync({ folderId: 1, hidden: true })
    })
    // Assert
    expect(invalidate.mock.calls.some((c) => JSON.stringify(c[0]?.queryKey) === JSON.stringify(qk.struct.all))).toBe(true)
    expect(qk.struct.tree(P, "tv")).toEqual(["struct", "tree", P, "tv"])
    expect(qk.struct.children(P, "tv", 3).slice(0, 4)).toEqual(qk.struct.tree(P, "tv")) // tree(p,v) 는 그 구성 조회의 접두
  })

  it("T-ui-structsync-05 [Business rule] a struct-changed event for the viewed structure only marks the gallery stale (no refetch); other structures don't touch it", async () => {
    const { api, client, wrapper } = harness()
    useSearchStore.getState().setView({ kind: "structNode", pluginId: P, providerId: "tv", node: 2 })
    const invalidate = vi.spyOn(client, "invalidateQueries")
    render(<Sync />, { wrapper })
    await waitFor(() => expect(screen.getByTestId("n")).toHaveTextContent("2"))
    await waitFor(() => expect(invalidate).toHaveBeenCalledTimes(0))
    // Act: 같은 구성
    await act(async () => {
      await api.structMoveAsset(P, "tv", [10], null)
    })
    // Assert: qk.search 는 refetchType none 으로만
    const searchCalls = invalidate.mock.calls.filter((c) => JSON.stringify(c[0]?.queryKey) === JSON.stringify(qk.search))
    expect(searchCalls.length).toBeGreaterThan(0)
    expect(searchCalls.every((c) => c[0]?.refetchType === "none")).toBe(true)
    invalidate.mockClear()
    // 다른 구성(movies)의 변경 — 갤러리 질의는 건드리지 않는다
    await act(async () => {
      await api.structMoveAsset(P, "movies", [11], null)
    })
    expect(invalidate.mock.calls.filter((c) => JSON.stringify(c[0]?.queryKey) === JSON.stringify(qk.search))).toHaveLength(0)
  })

  it("T-ui-structsync-06 [Business rule] viewing movies 분류되지 않음, a tv change (listed in excludedBy) marks the gallery stale without refetch; a numeric-node view is untouched", async () => {
    // Arrange
    const { api, client, wrapper } = harness()
    useSearchStore.getState().setView({ kind: "structNode", pluginId: P, providerId: "movies", node: "unclassified" })
    const invalidate = vi.spyOn(client, "invalidateQueries")
    render(<Sync />, { wrapper })
    await waitFor(() => expect(screen.getByTestId("n")).toHaveTextContent("2"))
    await waitFor(() => expect(pluginChanged).not.toBeNull())
    const searchCalls = () => invalidate.mock.calls.filter((c) => JSON.stringify(c[0]?.queryKey) === JSON.stringify(qk.search))
    invalidate.mockClear()
    // Act: 다른 구성(tv)의 변경
    await act(async () => {
      await api.structMoveAsset(P, "tv", [10], null)
    })
    // Assert
    expect(searchCalls().length).toBeGreaterThan(0)
    expect(searchCalls().every((c) => c[0]?.refetchType === "none")).toBe(true)
    // 숫자 노드 보기는 다른 구성에 의존하지 않는다 (05 와 같은 계약)
    act(() => useSearchStore.getState().setView({ kind: "structNode", pluginId: P, providerId: "movies", node: 10 }))
    invalidate.mockClear()
    await act(async () => {
      await api.structMoveAsset(P, "tv", [10], null, true)
    })
    expect(searchCalls()).toHaveLength(0)
  })
})

describe("card info batching", () => {
  it("T-ui-structsync-04 [Happy] requests made in the same tick become ONE struct_asset_info call; unknown ids resolve to null", async () => {
    // Arrange
    const fetch = vi.fn((ids: number[]) => Promise.resolve(ids.filter((i) => i !== 3).map((assetId) => ({ assetId, label: `L${assetId}`, overridden: false, suggestion: null }))))
    const b = new AssetInfoBatcher(fetch, 0)
    // Act
    const got = await Promise.all([b.load(1), b.load(2), b.load(3), b.load(1)])
    // Assert
    expect(fetch).toHaveBeenCalledTimes(1)
    expect(fetch.mock.calls[0][0]).toEqual([1, 2, 3])
    expect(got.map((g) => g?.label ?? null)).toEqual(["L1", "L2", null, "L1"])
  })

  it("T-ui-structsync-04b [Boundary] more than 200 ids are split into chunks of 200", async () => {
    const fetch = vi.fn((ids: number[]) => Promise.resolve(ids.map((assetId) => ({ assetId, label: null, overridden: false, suggestion: null }))))
    const b = new AssetInfoBatcher(fetch, 0)
    await Promise.all(Array.from({ length: 450 }, (_, i) => b.load(i + 1)))
    expect(fetch.mock.calls.map((c) => c[0].length)).toEqual([200, 200, 50])
  })

  it("T-ui-structsync-04c [External] a rejected fetch rejects every waiter of that chunk and the batcher keeps working afterwards", async () => {
    const fetch = vi.fn().mockRejectedValueOnce({ code: "plugin_disabled", message: "off" }).mockResolvedValue([{ assetId: 9, label: "ok", overridden: false, suggestion: null }])
    const b = new AssetInfoBatcher(fetch, 0)
    await expect(Promise.all([b.load(1), b.load(2)])).rejects.toMatchObject({ code: "plugin_disabled" })
    expect((await b.load(9))?.label).toBe("ok")
  })

  it("T-ui-structsync-04d [Business rule] useStructAssetInfo queries nothing outside a structure view and batches many cards inside one", async () => {
    const { api, wrapper } = harness()
    const spy = vi.spyOn(api, "structAssetInfo")
    const off = renderHook(() => useStructAssetInfo(null, 10), { wrapper })
    await act(async () => new Promise((r) => setTimeout(r, 40)))
    expect(spy).not.toHaveBeenCalled()
    off.unmount()
    const ids = [10, 15, 20, 25, 30]
    const { result } = renderHook(() => ids.map((id) => useStructAssetInfo({ pluginId: P, providerId: "tv" }, id)), { wrapper })
    await waitFor(() => expect(spy).toHaveBeenCalledTimes(1))
    expect(spy.mock.calls[0][2]).toEqual(ids)
    await waitFor(() => expect(result.current.every((r) => r !== undefined)).toBe(true))
  })
})
