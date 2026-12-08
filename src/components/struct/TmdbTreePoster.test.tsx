// Categories: Happy (T-ui-tmdb-10 poster / fallback icon / review badge) / Boundary (10b batching, only 1st level, non-tmdb tree) / External (10c meta failure keeps plain rows)
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { render, screen, waitFor, within } from "@testing-library/react"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import { StructNodeList } from "@/components/shell/StructTreeNode"
import i18n from "@/i18n"
import { ApiProvider } from "@/lib/api"
import { createMockApi } from "@/lib/api/mock"
import type { StructChildrenPage, StructNodeInfo } from "@/lib/ipc-contract-plugin"
import * as tmdb from "@/lib/ipc-tmdb"
import { nodeMeta } from "@/test/tmdb"

vi.mock("@/lib/ipc-plugin", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/ipc-plugin")>()),
  onStructChanged: vi.fn(() => Promise.resolve(() => undefined)),
}))
vi.mock("@/lib/ipc-tmdb", () => ({ tmdbNodeMeta: vi.fn(), onTmdbChanged: vi.fn(() => Promise.resolve(() => undefined)) }))

/** 보강 플러그인(이미지·동의의 주인)과 노드 소유자(노드 조회)는 서로 다른 플러그인이다 */
const P = "app.velio.tmdb"
const OWNER = "app.velio.series-mapper"
const IMG = "0123456789abcdef0123456789abcdef"
const node = (nodeId: number, title: string, hasChildren = false): StructNodeInfo => ({ nodeId, title, depth: 1, count: nodeId * 10, hasChildren, merged: false })

/** 노드 한 줄의 제목 버튼 — 메뉴·펼치기 버튼은 title 이 없다 */
const rowOf = (title: string) =>
  screen.getAllByRole("button").find((b) => b.getAttribute("title")?.startsWith(title)) as HTMLElement
const findRow = async (title: string) => {
  await waitFor(() => expect(rowOf(title)).toBeDefined())
  return rowOf(title)
}

function setup(opts: { tmdbPluginId: string | null; page?: StructChildrenPage }) {
  const api = createMockApi({ count: 10 })
  const page: StructChildrenPage = opts.page ?? { items: [node(1, "비밀의 숲"), node(2, "오징어 게임"), node(3, "새 시리즈"), node(4, "영화 노드")], nextCursor: null }
  vi.spyOn(api, "structChildren").mockResolvedValue(page)
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  render(
    <QueryClientProvider client={client}>
      <ApiProvider api={api}>
        <StructNodeList struct={{ pluginId: OWNER, providerId: "tv", tmdbPluginId: opts.tmdbPluginId }} parentId={null} indent={0} />
      </ApiProvider>
    </QueryClientProvider>,
  )
  return { api }
}

beforeEach(async () => {
  await i18n.changeLanguage("ko")
  vi.mocked(tmdb.tmdbNodeMeta).mockImplementation((_p, _v, ids) =>
    Promise.resolve(
      ids.map((id) => {
        if (id === 1) return nodeMeta({ nodeId: 1, state: "linked", origin: "auto", mediaType: "tv", tmdbId: 1, title: "The Forest", year: 2017, posterImageId: IMG })
        if (id === 2) return nodeMeta({ nodeId: 2, state: "review", origin: "auto", mediaType: "tv", tmdbId: 2, title: "Squid Game", year: 2021 })
        if (id === 4) return nodeMeta({ nodeId: 4, state: "linked", origin: "user", mediaType: "movie", tmdbId: 4, title: "Movie", year: 2000 })
        return nodeMeta({ nodeId: id })
      }),
    ),
  )
})
afterEach(() => vi.clearAllMocks())

describe("struct tree — TMDB posters", () => {
  it("T-ui-tmdb-10 [Happy] a linked node shows a lazy poster, others an icon; review adds a ⚠ badge with an accessible name; the node name stays the structure title", async () => {
    // Arrange + Act
    setup({ tmdbPluginId: P })
    const forest = await findRow("비밀의 숲")
    // Assert: 포스터 (지연 로딩, mamplugin URL)
    const poster = await within(forest).findByTestId("tmdb-poster")
    expect(poster).toHaveAttribute("loading", "lazy")
    expect(poster.getAttribute("src")).toMatch(new RegExp(`/${P}/${IMG}$`))
    expect(poster.getAttribute("src")).toContain("mamplugin")
    expect(poster.getAttribute("src")).not.toContain(OWNER)
    // 노드 이름은 구성 제목 그대로, 툴팁에 TMDB 제목·연도
    expect(forest).toHaveAccessibleName(/^비밀의 숲s?10$/)
    expect(forest).toHaveAttribute("title", "비밀의 숲 — The Forest (2017)")
    // review: 포스터 없음 + 배지
    const squid = rowOf("오징어 게임")
    expect(within(squid).queryByTestId("tmdb-poster")).not.toBeInTheDocument()
    expect(within(squid).getByRole("img", { name: "TMDB 확인 필요" })).toBeInTheDocument()
    expect(screen.getAllByRole("img", { name: "TMDB 확인 필요" })).toHaveLength(1)
    // 판단 전 노드는 배지·포스터 없음
    expect(within(rowOf("새 시리즈")).queryByRole("img")).not.toBeInTheDocument()
  })

  it("T-ui-tmdb-10b [Boundary] the visible page is requested once (≤500 ids, in order); nothing is requested for a non-TMDB tree", async () => {
    // Arrange + Act
    setup({ tmdbPluginId: P })
    await findRow("비밀의 숲")
    // Assert
    await waitFor(() => expect(tmdb.tmdbNodeMeta).toHaveBeenCalledTimes(1))
    expect(tmdb.tmdbNodeMeta).toHaveBeenCalledWith(OWNER, "tv", [1, 2, 3, 4])
  })

  it("T-ui-tmdb-10c [Boundary] a tree whose plugin has no meta source never calls tmdb_node_meta and keeps the plain rows", async () => {
    // Arrange + Act
    setup({ tmdbPluginId: null })
    const row = await findRow("비밀의 숲")
    // Assert
    expect(tmdb.tmdbNodeMeta).not.toHaveBeenCalled()
    expect(within(row).queryByTestId("tmdb-poster")).not.toBeInTheDocument()
    expect(row).toHaveAttribute("title", "비밀의 숲")
  })

  it("T-ui-tmdb-10d [External] a failed tmdb_node_meta keeps the plain rows (no error noise in the tree)", async () => {
    // Arrange
    vi.mocked(tmdb.tmdbNodeMeta).mockRejectedValue({ code: "plugin_disabled", message: "off" })
    // Act
    setup({ tmdbPluginId: P })
    const row = await findRow("비밀의 숲")
    await waitFor(() => expect(tmdb.tmdbNodeMeta).toHaveBeenCalled())
    // Assert
    expect(within(row).queryByTestId("tmdb-poster")).not.toBeInTheDocument()
    expect(screen.queryByRole("alert")).not.toBeInTheDocument()
  })

  it("T-ui-tmdb-10e [Validation] a malformed image id never becomes an img (falls back to the icon)", async () => {
    // Arrange
    vi.mocked(tmdb.tmdbNodeMeta).mockResolvedValue([nodeMeta({ nodeId: 1, state: "linked", mediaType: "movie", tmdbId: 1, title: "x", posterImageId: "../../etc" })])
    // Act
    setup({ tmdbPluginId: P, page: { items: [node(1, "비밀의 숲")], nextCursor: null } })
    const row = await findRow("비밀의 숲")
    await waitFor(() => expect(tmdb.tmdbNodeMeta).toHaveBeenCalled())
    // Assert
    expect(within(row).queryByTestId("tmdb-poster")).not.toBeInTheDocument()
  })
})
