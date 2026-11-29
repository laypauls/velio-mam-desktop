// Categories: Happy (T-ui-moment-04 arrow selection, 07 highlight nodes, 09 group rows) / Business rule (T-ui-moment-05 player keys with the list focused, 08 empty/degraded/not-ready/audio) / External (T-ui-moment-10 stale cursor)
import { fireEvent, screen, waitFor, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { createMockApi } from "@/lib/api/mock"
import type { MockMomentSeed } from "@/lib/api/mock-moments"
import type { MomentPage } from "@/lib/ipc-contract-moments"
import { useScenesStore } from "@/stores/scenes"
import { useViewStore } from "@/stores/view"
import { renderApp, stubLayout } from "@/test/layout"
import { stubMedia, useStubbedDetail } from "@/test/media"
import { COUNT, idsByType, sceneFixture, type SceneFixture } from "@/test/scenes"

const win = vi.hoisted(() => ({ setFullscreen: vi.fn(), isMaximized: vi.fn(), maximize: vi.fn(), setTheme: vi.fn() }))
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => win }))

beforeEach(() => {
  win.setFullscreen.mockReset().mockResolvedValue(undefined)
  win.isMaximized.mockReset().mockResolvedValue(false)
  win.maximize.mockReset().mockResolvedValue(undefined)
  win.setTheme.mockReset().mockResolvedValue(undefined)
  Element.prototype.hasPointerCapture ??= () => false
  Element.prototype.scrollIntoView ??= () => undefined
})
afterEach(() => {
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

const sceneButton = () => within(screen.getByRole("navigation", { name: "주 메뉴" })).getByRole("button", { name: "장면 검색" })
const results = () => screen.findByRole("listbox", { name: "장면 검색" })

/** 앱을 띄우고 장면 검색 화면에서 질의를 실행한다 */
async function search(api: SceneFixture["api"], query = "예산") {
  const user = userEvent.setup()
  renderApp(api)
  await screen.findByRole("listbox", { name: "미디어 목록" })
  await user.click(sceneButton())
  await user.type(await screen.findByRole("searchbox", { name: "장면 검색" }), `${query}{Enter}`)
  return user
}

/** 한 동영상에 시드 구간을 직접 정한 mock */
async function customApi(make: (v: number[], a: number[]) => MockMomentSeed[], extra: { notReady?: boolean } = {}) {
  const ids = await idsByType(COUNT)
  const api = createMockApi({ count: COUNT, moments: { seeds: make(ids.video, ids.audio), ...extra } })
  return { api, ...ids }
}

describe("scene results", () => {
  it("T-ui-moment-04 [Happy] ArrowDown/ArrowUp move the selection and open the preview at max(0, start − 1s) (start 500 → 0)", async () => {
    // Arrange
    stubLayout({ width: 1600 })
    stubMedia()
    const { api, video } = await customApi(([v]) => [
      { assetId: v, startMs: 500, endMs: 3000, text: "예산 시작" },
      { assetId: v, startMs: 192_000, endMs: 200_000, text: "예산 중간" },
    ])
    await useStubbedDetail(api)
    const user = await search(api)
    const list = await results()
    // Act: 첫 장면 클릭
    await user.click(await within(list).findByRole("option", { name: /예산 시작/ }))
    // Assert
    expect(useViewStore.getState().previewId).toBe(video[0])
    expect(useViewStore.getState().seekMs).toBe(0)
    expect(list).toHaveFocus()
    // Act + Assert: ↓ → 두 번째 장면, 1초 앞
    await user.keyboard("{ArrowDown}")
    expect(useScenesStore.getState().selected).toEqual({ assetId: video[0], startMs: 192_000 })
    expect(useViewStore.getState().seekMs).toBe(191_000)
    expect(useViewStore.getState().previewMark).toEqual({ assetId: video[0], startMs: 192_000, endMs: 200_000 })
    expect(list).toHaveAttribute("aria-activedescendant", expect.stringContaining(`${video[0]}-192000`))
    // Act + Assert: ↑ → 처음으로, 끝에서 더 가지 않는다
    await user.keyboard("{ArrowUp}{ArrowUp}")
    expect(useScenesStore.getState().selected?.startMs).toBe(500)
    expect(useViewStore.getState().seekMs).toBe(0)
  })

  it("T-ui-moment-05 [Business rule] with a player open, ↑↓ in the list do not change the volume and Space toggles play; Enter goes fullscreen", async () => {
    // Arrange
    stubLayout({ width: 1600 })
    const media = stubMedia()
    const { api } = await customApi(([v]) => [
      { assetId: v, startMs: 192_000, endMs: 200_000, text: "예산 하나" },
      { assetId: v, startMs: 2_465_000, endMs: 2_470_000, text: "예산 둘" },
    ])
    await useStubbedDetail(api)
    const user = await search(api)
    const list = await results()
    await user.click(await within(list).findByRole("option", { name: /예산 하나/ }))
    const video = await screen.findByLabelText<HTMLVideoElement>("clip.mp4", { selector: "video" })
    video.volume = 0.5
    // Act
    await user.keyboard("{ArrowDown}")
    await user.keyboard(" ")
    // Assert: 선택은 움직이고 음량은 그대로, 같은 자산이라 같은 요소가 새 위치로 이동
    expect(useScenesStore.getState().selected?.startMs).toBe(2_465_000)
    expect(video.volume).toBeCloseTo(0.5, 6)
    expect(video.currentTime).toBe(2464)
    expect(media.play).toHaveBeenCalledTimes(1)
    // Act: Enter
    await user.keyboard("{Enter}")
    // Assert
    expect(useViewStore.getState().fullscreen).toBe(true)
  })

  it("T-ui-moment-05b [Business rule] in fullscreen the hidden list no longer takes ↑↓ (volume changes, selection stays); Shift+↑↓ is never taken by the list", async () => {
    // Arrange
    stubLayout({ width: 1600 })
    stubMedia()
    const { api } = await customApi(([v]) => [
      { assetId: v, startMs: 192_000, endMs: 200_000, text: "예산 하나" },
      { assetId: v, startMs: 2_465_000, endMs: 2_470_000, text: "예산 둘" },
    ])
    await useStubbedDetail(api)
    const user = await search(api)
    const list = await results()
    await user.click(await within(list).findByRole("option", { name: /예산 하나/ }))
    const video = await screen.findByLabelText<HTMLVideoElement>("clip.mp4", { selector: "video" })
    video.volume = 0.5
    // Act 1: 수정자 + ↑↓ — 목록은 무시하고 플레이어가 처리한다
    const notPrevented = fireEvent.keyDown(list, { key: "ArrowDown", shiftKey: true })
    // Assert 1
    expect(notPrevented).toBe(false)
    expect(useScenesStore.getState().selected?.startMs).toBe(192_000)
    // Act 2: 전체화면 — 목록에 포커스가 남아도 ↑↓ 는 음량
    await user.keyboard("{Enter}")
    expect(useViewStore.getState().fullscreen).toBe(true)
    await user.keyboard("{ArrowUp}")
    // Assert 2
    expect(useScenesStore.getState().selected?.startMs).toBe(192_000)
    expect(video.volume).toBeCloseTo(0.55, 6)
  })

  it("T-ui-moment-07 [Validation] highlights are text nodes + <mark>: markup in a subtitle is shown literally and never executed", async () => {
    // Arrange
    stubLayout({ width: 1600 })
    const injected = '<script>window.__pwned = 1</script><img src=x onerror="window.__pwned = 2"> 예산 <b>굵게</b>'
    const { api } = await customApi(([v]) => [{ assetId: v, startMs: 1000, endMs: 5000, text: injected }])
    await search(api)
    const list = await results()
    // Assert
    const option = await within(list).findByRole("option")
    expect(Array.from(option.querySelectorAll("mark")).map((m) => m.textContent)).toEqual(["예산"])
    expect(option.querySelector("script, img[onerror], b")).toBeNull()
    expect(option.textContent).toContain("<script>window.__pwned = 1</script>")
    expect((window as unknown as { __pwned?: number }).__pwned).toBeUndefined()
  })

  it("T-ui-moment-08 [Business rule] empty result shows icon + title + coverage text + actions; an audio hit shows the audio icon; degraded and not-ready notices appear", async () => {
    // Arrange: 결과 없음
    stubLayout({ width: 1600 })
    const fx = await sceneFixture()
    await search(fx.api, "존재하지않는말")
    // Assert
    expect(await screen.findByRole("heading", { name: "일치하는 장면이 없습니다" })).toBeInTheDocument()
    expect(await screen.findByText(/자막이 있는 3개에서 ‘존재하지않는말’ 를 찾지 못했습니다/)).toBeInTheDocument()
    expect(screen.getByRole("button", { name: "라이브러리에서 파일 검색" })).toBeInTheDocument()
  })

  it("T-ui-moment-08b [Happy] an audio hit renders the audio icon on its header and row", async () => {
    // Arrange
    stubLayout({ width: 1600 })
    const fx = await sceneFixture()
    await search(fx.api, "재배치")
    // Assert
    const list = await results()
    expect((await within(list).findAllByRole("img", { name: "음성 파일" })).length).toBe(2)
  })

  it("T-ui-moment-08c [External] degraded pages show the notice; index_not_ready shows the preparing state with retry", async () => {
    // Arrange: degraded
    stubLayout({ width: 1600 })
    const fx = await sceneFixture()
    const real = fx.api.searchMoments.bind(fx.api)
    vi.spyOn(fx.api, "searchMoments").mockImplementation(async (req) => ({ ...(await real(req)), degraded: true }) satisfies MomentPage)
    await search(fx.api)
    // Assert
    expect(await screen.findByText("화면 채널 없이 말한 내용(자막)만 검색했습니다.")).toBeInTheDocument()
  })

  it("T-ui-moment-08d [External] index_not_ready shows the preparing state with a retry button", async () => {
    // Arrange
    stubLayout({ width: 1600 })
    const { api } = await customApi(() => [], { notReady: true })
    await search(api)
    // Assert
    expect(await screen.findByText(/장면 검색 색인을 준비하고 있습니다/)).toBeInTheDocument()
    expect(screen.getByRole("button", { name: "다시 시도" })).toBeInTheDocument()
  })

  it("T-ui-moment-09 [Happy] a file group shows 3 rows + 'more', the heat bar counts every hit, and expanding shows the rest", async () => {
    // Arrange
    stubLayout({ width: 1600 })
    const fx = await sceneFixture()
    const user = await search(fx.api)
    const list = await results()
    // Assert: 첫 묶음(일치 4건) — 장면 행 3개 + 더 보기, 막대 4곳
    const groupRows = await within(list).findAllByRole("option")
    expect(groupRows.filter((o) => o.getAttribute("data-asset-id") === String(fx.video[0]))).toHaveLength(3)
    const heat = within(list).getAllByTestId("scene-heat")[0]
    expect(heat).toHaveAttribute("aria-label", "파일 안 일치 위치 4곳")
    expect(heat.querySelectorAll("[data-heat-mark]")).toHaveLength(4)
    // Act
    await user.click(within(list).getByRole("button", { name: "장면 1개 더 보기" }))
    // Assert
    expect(within(list).getAllByRole("option").filter((o) => o.getAttribute("data-asset-id") === String(fx.video[0]))).toHaveLength(4)
    expect(within(list).getByRole("button", { name: "접기" })).toHaveAttribute("aria-expanded", "true")
  })

  it("T-ui-moment-10 [External] a stale cursor on the next page resets the query and reloads from the first page", async () => {
    // Arrange: 다음 페이지 커서를 한 번 낡았다고 거부한다
    stubLayout({ width: 1600 })
    const fx = await sceneFixture()
    const real = fx.api.searchMoments.bind(fx.api)
    const cursors: (string | null | undefined)[] = []
    let stale = true
    vi.spyOn(fx.api, "searchMoments").mockImplementation(async (req) => {
      cursors.push(req.cursor)
      if (req.cursor) {
        stale = false
        throw { code: "invalid_input", message: "stale cursor" }
      }
      return { ...(await real({ ...req, cursor: null })), nextCursor: stale ? "m1.0.old.1" : null }
    })
    await search(fx.api)
    // Assert: 첫 페이지 → (낡은 커서 거부) → 리셋 후 첫 페이지, 오류 화면 없이 결과가 보인다
    await waitFor(() => expect(cursors).toEqual([null, "m1.0.old.1", null]))
    const list = await results()
    expect((await within(list).findAllByRole("option")).length).toBeGreaterThan(0)
    expect(screen.queryByRole("alert")).toBeNull()
  })
})

describe("scene results keyboard guard", () => {
  it("T-ui-moment-04b [Validation] Ctrl/Alt/Shift + arrows are not taken by the list", async () => {
    // Arrange
    stubLayout({ width: 1600 })
    stubMedia()
    const fx = await sceneFixture()
    const user = await search(fx.api)
    const list = await results()
    await user.click(await within(list).findAllByRole("option").then((o) => o[0]))
    const before = useScenesStore.getState().selected
    // Act
    fireEvent.keyDown(list, { key: "ArrowDown", ctrlKey: true })
    // Assert
    expect(useScenesStore.getState().selected).toEqual(before)
  })
})
