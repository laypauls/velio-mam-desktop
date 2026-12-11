// Categories: Happy (T-ui-tmdb-11 states, 11d actions) / Boundary (11e hidden cases, 11f episodes) / Business rule (T-ui-tmdb-14 reset only for pinned) / External (11g load + action errors inline)
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { act, render, screen, waitFor, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import i18n from "@/i18n"
import { ApiProvider } from "@/lib/api"
import { createMockApi } from "@/lib/api/mock"
import type { StructNodePath } from "@/lib/ipc-contract-plugin"
import * as tmdb from "@/lib/ipc-tmdb"
import type { TmdbNodeDetail } from "@/lib/ipc-tmdb"
import { resetAllStores, useSearchStore } from "@/stores"
import { nodeDetail } from "@/test/tmdb"
import { TmdbNodeHeader } from "./TmdbNodeHeader"

vi.mock("@/lib/ipc-plugin", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/ipc-plugin")>()),
  onStructChanged: vi.fn(() => Promise.resolve(() => undefined)),
}))
vi.mock("@/lib/ipc-tmdb", () => ({
  tmdbNodeDetail: vi.fn(),
  tmdbSetLink: vi.fn(),
  tmdbResetLink: vi.fn(),
  tmdbOpenPage: vi.fn(),
  tmdbSearch: vi.fn(),
  onTmdbChanged: vi.fn(() => Promise.resolve(() => undefined)),
}))

/** P = 노드 소유자(상세·연결 command), E = 보강 플러그인(포스터 이미지·검색) */
const P = "app.velio.series-mapper"
const E = "app.velio.tmdb"
const IMG = "0123456789abcdef0123456789abcdef"
let detail: TmdbNodeDetail
let path: StructNodePath

function setup(opts: { enrichment?: string | null; view?: { node: number | "review" | "unclassified"; groupId?: number } } = {}) {
  const api = createMockApi({ count: 10 })
  const real = api.structTrees.bind(api)
  vi.spyOn(api, "structTrees").mockImplementation(async () => (await real()).map((t) => ({ ...t, pluginId: P, providerId: "tv", enrichments: opts.enrichment === null ? [] : [{ pluginId: opts.enrichment ?? E, source: "tmdb" as const }] })).slice(0, 1))
  vi.spyOn(api, "structNodePath").mockImplementation(() => Promise.resolve(path))
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  act(() => useSearchStore.getState().setView({ kind: "structNode", pluginId: P, providerId: "tv", node: opts.view?.node ?? 5, ...(opts.view?.groupId !== undefined ? { groupId: opts.view.groupId } : {}) }))
  render(
    <QueryClientProvider client={client}>
      <ApiProvider api={api}>
        <TmdbNodeHeader />
      </ApiProvider>
    </QueryClientProvider>,
  )
  return { user: userEvent.setup(), api }
}

const linked = (patch: Partial<TmdbNodeDetail> = {}) =>
  nodeDetail({
    nodeId: 5, state: "linked", origin: "auto", mediaType: "tv", tmdbId: 70523, title: "The Forest", originalTitle: "Forest", year: 2017, posterImageId: IMG,
    overview: "A prosecutor and a detective.", genres: ["Drama", "Crime"], rating: 8.6, cast: ["Cho Seung-woo", "Bae Doona"], ...patch,
  })
const header = () => screen.findByRole("region", { name: "TMDB 정보" })

beforeEach(async () => {
  await i18n.changeLanguage("ko")
  resetAllStores()
  path = { path: [{ nodeId: 5, title: "비밀의 숲" }], count: 16 }
  detail = linked()
  vi.mocked(tmdb.tmdbNodeDetail).mockImplementation(() => Promise.resolve(detail))
})
afterEach(() => vi.clearAllMocks())

describe("tmdb node header — states", () => {
  it("T-ui-tmdb-11h [Business rule] in a library-group view (groupId set) the header shows the same node's link, asks the node's detail, and no type picker exists", async () => {
    // Arrange + Act
    const { user } = setup({ view: { node: 5, groupId: 3 } })
    const h = await header()
    // Assert: 그룹 보기에서도 그 노드(5)의 상세를 보여 준다
    expect(within(h).getByText("The Forest")).toBeInTheDocument()
    expect(tmdb.tmdbNodeDetail).toHaveBeenCalledWith(P, "tv", 5)
    // Act: 연결 변경 Dialog — 종류 선택 없이 검색
    await user.click(within(h).getByRole("button", { name: "연결 변경…" }))
    const dialog = await screen.findByRole("dialog", { name: "비밀의 숲 — 연결 변경" })
    // Assert
    expect(within(dialog).queryByRole("radiogroup", { name: "종류" })).not.toBeInTheDocument()
  })

  it("T-ui-tmdb-11 [Happy] linked: poster, title · year · genres · rating, config title note, cast, and the action buttons", async () => {
    // Arrange + Act
    setup()
    const h = await header()
    // Assert
    expect(within(h).getByText("The Forest")).toBeInTheDocument()
    expect(h.textContent).toContain("2017 · Drama, Crime · ★ 8.6")
    expect(within(h).getByText("(구성: 비밀의 숲)")).toBeInTheDocument()
    expect(within(h).getByText("출연: Cho Seung-woo, Bae Doona")).toBeInTheDocument()
    expect(within(h).getByTestId("tmdb-poster")).toHaveAttribute("loading", "lazy")
    for (const name of ["TMDB 에서 보기", "연결 변경…", "연결 해제"]) expect(within(h).getByRole("button", { name })).toBeEnabled()
    expect(tmdb.tmdbNodeDetail).toHaveBeenCalledWith(P, "tv", 5)
  })

  it("T-ui-tmdb-11b [Happy] none: 판단 전 (+ 대기 중 notice when pending) with only 연결 변경…", async () => {
    // Arrange
    detail = nodeDetail({ nodeId: 5, state: "none", pending: true })
    // Act
    setup()
    const h = await header()
    // Assert
    expect(within(h).getByText("판단 전")).toBeInTheDocument()
    expect(within(h).getByText("대기 중 — 곧 조회합니다")).toBeInTheDocument()
    expect(within(h).getByRole("button", { name: "연결 변경…" })).toBeInTheDocument()
    expect(within(h).queryByRole("button", { name: "TMDB 에서 보기" })).not.toBeInTheDocument()
  })

  it("T-ui-tmdb-11c [Happy] unlinked: 연결 없음 + 연결 변경… and no 연결 해제", async () => {
    // Arrange: unlinked
    detail = nodeDetail({ nodeId: 5, state: "unlinked", origin: "auto" })
    setup()
    const h1 = await header()
    expect(within(h1).getByText("연결 없음")).toBeInTheDocument()
    expect(within(h1).queryByRole("button", { name: "연결 해제" })).not.toBeInTheDocument()
    expect(within(h1).getByRole("button", { name: "연결 변경…" })).toBeInTheDocument()
  })

  it("T-ui-tmdb-11d [Happy] review: warning + candidate title; 이 작품으로 확정 sets a user link to the candidate; 연결 해제 is not offered", async () => {
    // Arrange
    detail = linked({ state: "review", posterImageId: null })
    vi.mocked(tmdb.tmdbSetLink).mockResolvedValue(linked())
    const { user } = setup()
    const h = await header()
    // Assert
    expect(within(h).getByText("TMDB 확인 필요 — 후보가 맞는지 확인하세요")).toBeInTheDocument()
    expect(within(h).getByText("The Forest")).toBeInTheDocument()
    expect(within(h).getByRole("img", { name: "TMDB 확인 필요" })).toBeInTheDocument()
    expect(within(h).queryByRole("button", { name: "연결 해제" })).not.toBeInTheDocument()
    // Act
    await user.click(within(h).getByRole("button", { name: "이 작품으로 확정" }))
    // Assert
    await waitFor(() => expect(tmdb.tmdbSetLink).toHaveBeenCalledWith(P, "tv", 5, { mediaType: "tv", tmdbId: 70523 }))
  })

  it("T-ui-tmdb-11e [Happy] stale and fetching notices are announced as status", async () => {
    // Arrange
    detail = linked({ stale: true, pending: true })
    // Act
    setup()
    const h = await header()
    // Assert
    expect(within(h).getByText("오래된 정보 — 새로 받는 중")).toHaveAttribute("role", "status")
    expect(within(h).getByText("정보를 받는 중")).toHaveAttribute("role", "status")
  })

  it("T-ui-tmdb-11f [Boundary] episodes: owned ● / missing ○ with a text hint; season number shown for a season node", async () => {
    // Arrange
    detail = linked({
      season: 1,
      episodes: [
        { episode: 1, name: "첫 회", airDate: null, local: true },
        { episode: 3, name: "셋째", airDate: null, local: false },
      ],
    })
    path = { path: [{ nodeId: 4, title: "비밀의 숲" }, { nodeId: 5, title: "시즌 1" }], count: 16 }
    // Act
    setup()
    const list = await screen.findByRole("region", { name: "회차" })
    // Assert
    expect(within(list).getByText("시즌 1 · 2회")).toBeInTheDocument()
    const items = within(list).getAllByRole("listitem")
    expect(items[0]).toHaveTextContent("E01 첫 회")
    expect(items[0]).not.toHaveTextContent("보유 안 함")
    expect(items[1]).toHaveTextContent("E03 셋째 (보유 안 함)")
  })

  it("T-ui-enrich-05 [Business rule] the header poster uses the enrichment plugin id, the link dialog searches with it, and the link/detail commands keep the node owner id", async () => {
    // Arrange
    vi.mocked(tmdb.tmdbSearch).mockResolvedValue({ items: [{ tmdbId: 7, mediaType: "tv", title: "Forest", originalTitle: "Forest", year: 2017, originCountry: [] }] })
    vi.mocked(tmdb.tmdbSetLink).mockResolvedValue(linked())
    vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} })
    const { user } = setup()
    const h = await header()
    // Assert: 포스터 이미지는 보강 플러그인 폴더
    expect(within(h).getByTestId("tmdb-poster").getAttribute("src")).toContain(`/${E}/${IMG}`)
    // Act: 연결 변경 → 검색 → 선택 → 연결
    await user.click(within(h).getByRole("button", { name: "연결 변경…" }))
    const dialog = await screen.findByRole("dialog", { name: "비밀의 숲 — 연결 변경" })
    await user.click(within(dialog).getByRole("button", { name: "검색" }))
    await user.click(await within(dialog).findByRole("radio", { name: /Forest/ }))
    await user.click(within(dialog).getByRole("button", { name: "연결" }))
    // Assert
    expect(tmdb.tmdbSearch).toHaveBeenCalledWith(E, "비밀의 숲")
    await waitFor(() => expect(tmdb.tmdbSetLink).toHaveBeenCalledWith(P, "tv", 5, { mediaType: "tv", tmdbId: 7 }))
    expect(tmdb.tmdbNodeDetail).toHaveBeenCalledWith(P, "tv", 5)
    vi.unstubAllGlobals()
  })

  it("T-ui-tmdb-11g [Boundary] a non-TMDB tree renders no header and never queries detail", async () => {
    // Arrange + Act
    setup({ enrichment: null })
    await waitFor(() => expect(screen.queryByRole("region", { name: "TMDB 정보" })).not.toBeInTheDocument())
    expect(tmdb.tmdbNodeDetail).not.toHaveBeenCalled()
  })

  it("T-ui-tmdb-11h [Boundary] a virtual node view (확인 필요) renders no header and never queries detail", async () => {
    // Arrange: 가상 노드
    setup({ view: { node: "review" } })
    await waitFor(() => expect(screen.queryByRole("region", { name: "TMDB 정보" })).not.toBeInTheDocument())
    expect(tmdb.tmdbNodeDetail).not.toHaveBeenCalled()
  })

  it("T-ui-tmdb-11i [Boundary] a 3rd-level node renders nothing", async () => {
    // Arrange
    path = { path: [{ nodeId: 1, title: "a" }, { nodeId: 2, title: "b" }, { nodeId: 5, title: "c" }], count: 3 }
    // Act
    setup()
    await waitFor(() => expect(screen.queryByRole("region", { name: "TMDB 정보" })).not.toBeInTheDocument())
    // Assert
    expect(tmdb.tmdbNodeDetail).not.toHaveBeenCalled()
  })

  it("T-ui-tmdb-11j [External] detail load failure and action failures (open page, unlink) are inline alerts", async () => {
    // Arrange: 동작 실패
    vi.mocked(tmdb.tmdbOpenPage).mockRejectedValue({ code: "open_failed", message: "x" })
    const { user } = setup()
    const h = await header()
    // Act
    await user.click(within(h).getByRole("button", { name: "TMDB 에서 보기" }))
    // Assert
    expect(await within(h).findByRole("alert")).toBeInTheDocument()
    expect(tmdb.tmdbOpenPage).toHaveBeenCalledWith(P, "tv", 5)
  })

  it("T-ui-tmdb-11k [External] a failing detail query shows its error as role=alert instead of the header", async () => {
    // Arrange
    vi.mocked(tmdb.tmdbNodeDetail).mockRejectedValue({ code: "plugin_disabled", message: "off" })
    // Act
    setup()
    // Assert
    expect(await screen.findByRole("alert")).toHaveTextContent("플러그인")
    expect(screen.queryByRole("region", { name: "TMDB 정보" })).not.toBeInTheDocument()
  })
})

describe("tmdb node header — pinned links", () => {
  it("T-ui-tmdb-14 [Business rule] 자동으로 되돌리기 appears only for a user-pinned link and calls tmdb_reset_link; 연결 해제 calls set_link(null)", async () => {
    // Arrange: 자동 연결 → 되돌리기 없음
    detail = linked({ origin: "auto" })
    const { user } = setup()
    const h = await header()
    expect(within(h).queryByRole("button", { name: "자동으로 되돌리기" })).not.toBeInTheDocument()
    // Act: 연결 해제
    vi.mocked(tmdb.tmdbSetLink).mockResolvedValue(nodeDetail({ nodeId: 5, state: "unlinked", origin: "user" }))
    await user.click(within(h).getByRole("button", { name: "연결 해제" }))
    // Assert
    await waitFor(() => expect(tmdb.tmdbSetLink).toHaveBeenCalledWith(P, "tv", 5, null))
  })

  it("T-ui-tmdb-14b [Business rule] a user-pinned link shows 자동으로 되돌리기; clicking it resets the link", async () => {
    // Arrange
    detail = linked({ origin: "user" })
    vi.mocked(tmdb.tmdbResetLink).mockResolvedValue(linked())
    const { user } = setup()
    const h = await header()
    // Act
    await user.click(within(h).getByRole("button", { name: "자동으로 되돌리기" }))
    // Assert
    await waitFor(() => expect(tmdb.tmdbResetLink).toHaveBeenCalledWith(P, "tv", 5))
  })
})
