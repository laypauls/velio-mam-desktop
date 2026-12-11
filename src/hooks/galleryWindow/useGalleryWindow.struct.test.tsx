// Categories: Business rule (T-ui-structreq-01..03 request builder) / External (T-ui-structwin-01 stale cursor, 02 struct errors) / Concurrency (T-ui-structwin-03 generation, 04 idempotent invalidation)
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { act, renderHook, waitFor } from "@testing-library/react"
import type { ReactNode } from "react"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { ApiProvider } from "@/lib/api"
import { createMockApi } from "@/lib/api/mock"
import { MOCK_STRUCT_PLUGIN } from "@/lib/api/mock-struct"
import { useStructMoveAssets } from "../useStructEdits"
import { useStructSync } from "../useStruct"
import { useSearchRequest } from "../useSearchAssets"
import { DEFAULT_FILTERS, DEFAULT_SORT, resetAllStores, useSearchStore } from "@/stores"
import { useGalleryWindow } from "./useGalleryWindow"

const toastInfo = vi.hoisted(() => vi.fn())
vi.mock("sonner", () => ({ toast: { info: toastInfo, error: vi.fn(), success: vi.fn() } }))

const P = MOCK_STRUCT_PLUGIN
/** 노드 1(브레이킹 배드 = 시즌 1·2 하위 포함) — 영상의 일부라 큰 mock 에서 여러 블록이 된다 */
const VIEW = { kind: "structNode", pluginId: P, providerId: "tv", node: 1 } as const

beforeEach(() => {
  toastInfo.mockClear()
  resetAllStores()
})
afterEach(() => vi.restoreAllMocks())

function harness(api: ReturnType<typeof createMockApi>) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, refetchOnWindowFocus: false } } })
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>
      <ApiProvider api={api}>{children}</ApiProvider>
    </QueryClientProvider>
  )
  return { client, wrapper }
}

describe("structure view request builder", () => {
  it("T-ui-structreq-01 [Business rule] in a structure view the request has query '' , structOrder asc and only kind/offline/missing user filters + structNode", () => {
    // Arrange: 사용자가 검색어·의미 모드·정렬·세부 필터를 모두 건드린 상태
    act(() => {
      const s = useSearchStore.getState()
      s.setQuery("busan")
      s.setMode("hybrid")
      s.setSort({ field: "name", direction: "desc" })
      s.patchFilters({ mediaTypes: ["video"], includeOffline: false, includeMissing: true, favoritesOnly: true, ratingMin: 2, tagIds: [3], sizeMin: 5, folder: { folderId: 1, relPath: "", recursive: true } })
      s.setView(VIEW)
    })
    // Act
    const { result } = renderHook(() => useSearchRequest())
    // Assert
    const { structNode, mediaTypes, includeOffline, includeMissing, ...rest } = result.current.filters
    expect(result.current.query).toBe("")
    expect(result.current.sort).toEqual({ field: "structOrder", direction: "asc" })
    expect(result.current).not.toHaveProperty("mode")
    expect(structNode).toEqual({ pluginId: P, providerId: "tv", node: 1 })
    expect({ mediaTypes, includeOffline, includeMissing }).toEqual({ mediaTypes: ["video"], includeOffline: false, includeMissing: true })
    const { mediaTypes: _m, includeOffline: _o, includeMissing: _i, ...defaults } = DEFAULT_FILTERS
    expect(rest).toEqual(defaults)
  })

  it("T-ui-structreq-02 [Business rule] leaving the structure view restores the user's own query, sort and filters, with no structNode and no structOrder", () => {
    // Arrange
    act(() => {
      const s = useSearchStore.getState()
      s.setQuery("busan")
      s.setSort({ field: "name", direction: "desc" })
      s.setView(VIEW)
    })
    const { result } = renderHook(() => useSearchRequest())
    expect(result.current.sort.field).toBe("structOrder")
    // Act
    act(() => useSearchStore.getState().setView({ kind: "all" }))
    // Assert
    expect(result.current.query).toBe("busan")
    expect(result.current.sort).toEqual({ field: "name", direction: "desc" })
    expect(result.current.filters).not.toHaveProperty("structNode")
  })

  it("T-ui-structreq-03 [Validation] structOrder never leaks outside a structure view (falls back to the default sort), so the backend never sees it without a node", () => {
    // Arrange: 구성 보기 밖인데 사용자 정렬이 structOrder 로 남은 상태(복원 경로)
    act(() => useSearchStore.getState().setSort({ field: "structOrder", direction: "asc" }))
    // Act
    const { result } = renderHook(() => useSearchRequest())
    // Assert
    expect(result.current.sort).toEqual(DEFAULT_SORT)
  })
})

describe("structure view gallery window", () => {
  it("T-ui-structwin-01 [External] a rejected cursor (invalid_input) in a structure view resets once, re-reads the index and recovers", async () => {
    // Arrange
    const api = createMockApi({ count: 12000, seed: 3 })
    act(() => useSearchStore.getState().setView(VIEW))
    const real = api.searchAssets.bind(api)
    let rejected = 0
    const spy = vi.spyOn(api, "searchAssets").mockImplementation(async (req) => {
      if (req.cursor !== null && rejected === 0) {
        rejected++
        throw { code: "invalid_input", message: "cursor" }
      }
      return real(req)
    })
    const idx = vi.spyOn(api, "searchIndex")
    const { wrapper } = harness(api)
    // Act
    const { result } = renderHook(() => useGalleryWindow({ mode: "infinite", pageSize: 100 }), { wrapper })
    // Assert: 구성 요청 모양과 복구
    await waitFor(() => expect(result.current.total).toBeGreaterThan(100))
    await waitFor(() => expect(result.current.getItem(100)).toBeDefined())
    expect(rejected).toBe(1)
    expect(toastInfo).toHaveBeenCalledTimes(1)
    expect(result.current.isError).toBe(false)
    expect(idx).toHaveBeenCalledTimes(2)
    for (const [req] of spy.mock.calls) {
      expect(req.query).toBe("")
      expect(req.sort).toEqual({ field: "structOrder", direction: "asc" })
      expect(req.filters.structNode).toEqual({ pluginId: P, providerId: "tv", node: 1 })
    }
  })

  it("T-ui-structwin-02 [External] a non-cursor structure error (plugin_disabled) surfaces isError instead of looping", async () => {
    // Arrange
    const api = createMockApi({ count: 3000, seed: 3 })
    act(() => useSearchStore.getState().setView(VIEW))
    const spy = vi.spyOn(api, "searchAssets").mockRejectedValue({ code: "plugin_disabled", message: "off" })
    const { wrapper } = harness(api)
    // Act
    const { result } = renderHook(() => useGalleryWindow({ mode: "infinite", pageSize: 100 }), { wrapper })
    // Assert
    await waitFor(() => expect(result.current.isError).toBe(true))
    const calls = spy.mock.calls.length
    await act(async () => new Promise((r) => setTimeout(r, 40)))
    expect(spy.mock.calls.length).toBe(calls)
    expect(toastInfo).not.toHaveBeenCalled()
  })

  it("T-ui-structwin-03 [Concurrency] a generation change in a structure view drops cached blocks, re-reads the index and keeps the structure request", async () => {
    // Arrange
    const generation = { value: 0 }
    const api = createMockApi({ count: 12000, seed: 3, searchGeneration: generation })
    act(() => useSearchStore.getState().setView(VIEW))
    const idx = vi.spyOn(api, "searchIndex")
    const { wrapper } = harness(api)
    const { result } = renderHook(() => useGalleryWindow({ mode: "infinite", pageSize: 100 }), { wrapper })
    await waitFor(() => expect(result.current.getItem(0)).toBeDefined())
    expect(result.current.generation).toBe(0)
    // Act
    generation.value += 1
    act(() => result.current.requestRange(100, 110))
    // Assert
    await waitFor(() => expect(result.current.generation).toBe(1))
    await waitFor(() => expect(result.current.getItem(105)).toBeDefined())
    expect(idx).toHaveBeenCalledTimes(2)
    expect(result.current.isError).toBe(false)
    expect(result.current.request.filters.structNode?.node).toBe(1)
  })

  it("T-ui-structwin-04 [Concurrency] the edit response and plugin://struct-changed both arriving refetch the index once (idempotent invalidation) and the gallery stays consistent", async () => {
    // Arrange: 갤러리 + 구성 동기화 + 편집 훅. mock 의 편집은 이벤트를 즉시 방출한다 (= 응답과 이벤트 둘 다 도착)
    const api = createMockApi({ count: 12000, seed: 3 })
    act(() => useSearchStore.getState().setView(VIEW))
    const idx = vi.spyOn(api, "searchIndex")
    const { wrapper } = harness(api)
    const { result } = renderHook(
      () => {
        useStructSync()
        return { win: useGalleryWindow({ mode: "infinite", pageSize: 100 }), move: useStructMoveAssets() }
      },
      { wrapper },
    )
    await waitFor(() => expect(result.current.win.getItem(0)).toBeDefined())
    await waitFor(() => expect(idx).toHaveBeenCalledTimes(1))
    const first = result.current.win.getItem(0)!.assetId
    const totalBefore = result.current.win.total
    // Act: 첫 항목을 구성에서 제외
    await act(async () => {
      await result.current.move.mutateAsync({ pluginId: P, providerId: "tv", assetIds: [first], nodeId: null })
    })
    // Assert
    await waitFor(() => expect(result.current.win.total).toBe(totalBefore - 1))
    await waitFor(() => expect(result.current.win.getItem(0)).toBeDefined())
    await act(async () => new Promise((r) => setTimeout(r, 40)))
    expect(idx).toHaveBeenCalledTimes(2) // 초기 1 + 편집 뒤 1 (이벤트가 두 번째 재조회를 만들지 않는다)
    expect(result.current.win.getItem(0)!.assetId).not.toBe(first)
    expect(result.current.win.isError).toBe(false)
  })
})
