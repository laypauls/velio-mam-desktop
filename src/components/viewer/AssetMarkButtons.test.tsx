// Categories: Happy (T-ui-mark-01 rating set, 02 rating clear, 03 favorite toggle, 04 collection add, 05 collection remove)
//             Validation/External (T-ui-mark-06 mutation failure toast) / Concurrency (T-ui-mark-07 pending disabled)
//             Boundary (T-ui-mark-08 no asset) / Regression (T-ui-mark-09 Esc in open popover does not close the viewer)
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { toast } from "sonner"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { ApiProvider, type UiApi } from "@/lib/api"
import { createMockApi } from "@/lib/api/mock"
import type { AssetDetail } from "@/lib/ipc-contract"
import { resetAllStores, useViewStore } from "@/stores"
import { useViewerLifecycle } from "./ContentViewer"
import { ViewerHeader } from "./ViewerHeader"

vi.mock("sonner", () => ({ toast: { error: vi.fn(), warning: vi.fn(), info: vi.fn(), success: vi.fn() } }))

class NoopResizeObserver {
  observe(): void {}
  unobserve(): void {}
  disconnect(): void {}
}

beforeEach(() => {
  resetAllStores()
  vi.stubGlobal("ResizeObserver", NoopResizeObserver)
  Element.prototype.hasPointerCapture ??= () => false
  Element.prototype.scrollIntoView ??= () => undefined
})
afterEach(() => {
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

function Harness({ asset }: { asset: AssetDetail | undefined }) {
  useViewerLifecycle()
  return <ViewerHeader asset={asset} onClose={() => useViewStore.getState().closePreview()} />
}

async function setup(patch: Partial<AssetDetail> = {}, withAsset = true) {
  const api: UiApi = createMockApi({ count: 5 })
  const base = await api.getAssetDetail(3)
  const asset: AssetDetail = { ...base, assetId: 3, rating: 0, favorite: false, ...patch }
  const setRating = vi.spyOn(api, "setRating").mockResolvedValue(undefined)
  const setFavorite = vi.spyOn(api, "setFavorite").mockResolvedValue(undefined)
  const addToCollection = vi.spyOn(api, "addToCollection").mockResolvedValue(undefined)
  const removeFromCollection = vi.spyOn(api, "removeFromCollection").mockResolvedValue(undefined)
  vi.spyOn(api, "listCollections").mockResolvedValue([
    { collectionId: 7, name: "마블 시리즈", assetCount: 12 },
    { collectionId: 8, name: "참고 장면", assetCount: 4 },
  ] as Awaited<ReturnType<UiApi["listCollections"]>>)
  vi.spyOn(api, "collectionMembership").mockResolvedValue([{ collectionId: 7, count: 1 }])
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  const view = render(
    <ApiProvider api={api}>
      <QueryClientProvider client={queryClient}>
        <Harness asset={withAsset ? asset : undefined} />
      </QueryClientProvider>
    </ApiProvider>
  )
  return { api, user: userEvent.setup(), setRating, setFavorite, addToCollection, removeFromCollection, view }
}

describe("asset mark buttons in the viewer header", () => {
  it("T-ui-mark-01 [Happy] the rating popover sets the clicked star for the viewed asset", async () => {
    // Arrange
    const { user, setRating } = await setup({ rating: 2 })
    // Act
    await user.click(screen.getByRole("button", { name: "별점" }))
    await user.click(await screen.findByRole("radio", { name: "별점 4점" }))
    // Assert
    expect(setRating).toHaveBeenCalledWith([3], 4)
  })

  it("T-ui-mark-02 [Happy] clicking the current star clears the rating (0)", async () => {
    // Arrange
    const { user, setRating } = await setup({ rating: 3 })
    // Act
    await user.click(screen.getByRole("button", { name: "별점" }))
    await user.click(await screen.findByRole("radio", { name: "별점 3점" }))
    // Assert
    expect(setRating).toHaveBeenCalledWith([3], 0)
  })

  it("T-ui-mark-03 [Happy] the heart toggles favorite for the viewed asset", async () => {
    // Arrange
    const { user, setFavorite } = await setup({ favorite: false })
    // Act
    await user.click(screen.getByRole("button", { name: "즐겨찾기" }))
    // Assert
    expect(setFavorite).toHaveBeenCalledWith([3], true)
  })

  it("T-ui-mark-04 [Happy] the collection menu adds the asset and stays open", async () => {
    // Arrange
    const { user, addToCollection } = await setup()
    await user.click(screen.getByRole("button", { name: "컬렉션에 추가" }))
    // Act
    await user.click(await screen.findByRole("menuitemcheckbox", { name: /참고 장면/ }))
    // Assert
    expect(addToCollection).toHaveBeenCalledWith(8, [3])
    expect(screen.getByRole("menu")).toBeInTheDocument()
  })

  it("T-ui-mark-05 [Happy] a checked collection is removed on click", async () => {
    // Arrange
    const { user, removeFromCollection } = await setup()
    await user.click(screen.getByRole("button", { name: "컬렉션에 추가" }))
    const item = await screen.findByRole("menuitemcheckbox", { name: /마블 시리즈/ })
    await waitFor(() => expect(item).toHaveAttribute("aria-checked", "true"))
    // Act
    await user.click(item)
    // Assert
    expect(removeFromCollection).toHaveBeenCalledWith(7, [3])
  })

  it("T-ui-mark-06 [External] a failed favorite mutation shows an error toast", async () => {
    // Arrange
    const { user, setFavorite } = await setup()
    setFavorite.mockRejectedValue({ code: "internal", message: "x" })
    // Act
    await user.click(screen.getByRole("button", { name: "즐겨찾기" }))
    // Assert
    await waitFor(() => expect(toast.error).toHaveBeenCalledWith("알 수 없는 오류가 발생했습니다."))
  })

  it("T-ui-mark-07 [Concurrency] the heart is disabled while the mutation is pending", async () => {
    // Arrange
    const { user, setFavorite } = await setup()
    let release: () => void = () => undefined
    setFavorite.mockImplementation(() => new Promise<void>((resolve) => (release = resolve)))
    const heart = screen.getByRole("button", { name: "즐겨찾기" })
    // Act
    await user.click(heart)
    // Assert
    await waitFor(() => expect(heart).toBeDisabled())
    await act(async () => release())
    await waitFor(() => expect(heart).toBeEnabled())
  })

  it("T-ui-mark-08 [Boundary] no mark buttons while the asset detail is not loaded", async () => {
    // Arrange / Act
    await setup({}, false)
    // Assert: 닫기 버튼만 있다
    expect(screen.queryByRole("button", { name: "별점" })).not.toBeInTheDocument()
    expect(screen.queryByRole("button", { name: "즐겨찾기" })).not.toBeInTheDocument()
    expect(screen.queryByRole("button", { name: "컬렉션에 추가" })).not.toBeInTheDocument()
  })

  it("T-ui-mark-09 [Regression] Esc inside the open rating popover closes only the popover, not the viewer", async () => {
    // Arrange
    const { user } = await setup()
    act(() => useViewStore.getState().openPreview(3))
    await user.click(screen.getByRole("button", { name: "별점" }))
    const star = await screen.findByRole("radio", { name: "별점 1점" })
    // Act
    fireEvent.keyDown(star, { key: "Escape" })
    // Assert
    await waitFor(() => expect(screen.queryByRole("radiogroup")).not.toBeInTheDocument())
    expect(useViewStore.getState().previewId).toBe(3)
  })
})
