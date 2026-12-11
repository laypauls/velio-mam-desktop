// Categories: External (T-ui-moment-10b stale cursor on a refetch of page >= 2 resets to the first page)
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { act, renderHook, waitFor } from "@testing-library/react"
import type { ReactNode } from "react"
import { afterEach, describe, expect, it, vi } from "vitest"
import { ApiProvider } from "@/lib/api"
import { resetAllStores, useScenesStore } from "@/stores"
import { sceneFixture } from "@/test/scenes"
import { qk } from "./keys"
import { useMoments } from "./useMoments"

afterEach(() => vi.restoreAllMocks())

describe("useMoments", () => {
  it("T-ui-moment-10b [External] after an index rebuild, refetching page 2 with an old cursor fails invalid_input and the query resets to page 1", async () => {
    // Arrange: 다음 페이지가 항상 있고, 세대가 바뀐 뒤에는 옛 커서를 거부한다
    resetAllStores()
    const fx = await sceneFixture()
    const real = fx.api.searchMoments.bind(fx.api)
    const cursors: (string | null | undefined)[] = []
    let rebuilt = false
    let reset = false
    vi.spyOn(fx.api, "searchMoments").mockImplementation(async (req) => {
      cursors.push(req.cursor)
      if (req.cursor && rebuilt && !reset) {
        reset = true
        throw { code: "invalid_input", message: "stale cursor" }
      }
      return { ...(await real({ ...req, cursor: null })), nextCursor: reset ? null : "m1.0.x.1" }
    })
    const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    const wrapper = ({ children }: { children: ReactNode }) => (
      <ApiProvider api={fx.api}>
        <QueryClientProvider client={qc}>{children}</QueryClientProvider>
      </ApiProvider>
    )
    act(() => useScenesStore.getState().setQuery("예산"))
    const { result } = renderHook(() => useMoments(), { wrapper })
    await waitFor(() => expect(result.current.data?.pages).toHaveLength(1))
    act(() => void result.current.fetchNextPage())
    await waitFor(() => expect(result.current.data?.pages).toHaveLength(2))
    // Act: 재구축 뒤 무효화
    rebuilt = true
    await act(async () => void (await qc.invalidateQueries({ queryKey: qk.momentsAll })))
    // Assert: 첫 페이지부터 다시 읽고 오류 없이 결과가 남는다
    await waitFor(() => expect(cursors[cursors.length - 1]).toBeNull())
    await waitFor(() => expect(result.current.isError).toBe(false))
    expect(cursors.filter((c) => c === "m1.0.x.1").length).toBeGreaterThanOrEqual(2)
    expect(result.current.data?.pages[0].items.length).toBeGreaterThan(0)
  })
})
