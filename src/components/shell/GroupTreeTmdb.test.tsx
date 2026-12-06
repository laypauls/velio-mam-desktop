// Categories: Business rule (T-ui-tmdb-15 one series tree with metaSource tmdb shows posters, 15d two trees stay separate) / Boundary (15b tmdb_node_meta asked for the single tree; 15c metaSource null = plain nodes, no TMDB request)
import { screen, waitFor, within } from "@testing-library/react"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import i18n from "@/i18n"
import type { UiApi } from "@/lib/api"
import type { StructChildrenPage, StructNodeInfo, StructTreeInfo } from "@/lib/ipc-contract-plugin"
import * as tmdb from "@/lib/ipc-tmdb"
import { groupsRegion, setupGroups } from "@/test/libraryGroups"
import { nodeMeta } from "@/test/tmdb"

vi.mock("@/lib/ipc-plugin", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/ipc-plugin")>()),
  pluginList: vi.fn(() => Promise.resolve([])),
  onPluginChanged: vi.fn(() => Promise.resolve(() => undefined)),
  onStructChanged: vi.fn(() => Promise.resolve(() => undefined)),
  pluginContributions: vi.fn(() => Promise.resolve({ menuItems: [], exportProviders: [] })),
}))
vi.mock("@/lib/ipc-tmdb", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/ipc-tmdb")>()),
  tmdbNodeMeta: vi.fn(),
  onTmdbChanged: vi.fn(() => Promise.resolve(() => undefined)),
}))

const SERIES_MAPPER = "app.velio.series-mapper"
const TMDB_MAPPER = "app.velio.tmdb-mapper"
const IMG = "0123456789abcdef0123456789abcdef"

const tree = (pluginId: string, title: string, metaSource: "tmdb" | null): StructTreeInfo => ({
  pluginId, providerId: "series", title, pluginName: title, maxDepth: 2, classified: 3, unclassified: 0, review: 0, unprocessed: 0, rootCount: 3, excludedBy: [], metaSource,
})
const node = (nodeId: number, title: string): StructNodeInfo => ({ nodeId, title, depth: 1, count: nodeId * 10, hasChildren: false, merged: false })
const page: StructChildrenPage = { items: [node(1, "비밀의 숲"), node(2, "오징어 게임"), node(3, "새 시리즈")], nextCursor: null }

/** 그룹 1개 + 주어진 구성 트리들(그룹 범위 조회) */
async function setup(trees: StructTreeInfo[]) {
  const prepare = (api: UiApi) => {
    vi.spyOn(api, "structTrees").mockResolvedValue(trees)
    vi.spyOn(api, "structChildren").mockResolvedValue(page)
  }
  const ctx = await setupGroups({ groups: [["TV", [2]]], prepare })
  await ctx.user.click(await within(groupsRegion()).findByRole("button", { name: "TV 펼치기" }))
  return ctx
}

const rowOf = (scope: HTMLElement, title: string) => within(scope).getByRole("button", { name: new RegExp(`^(TMDB 확인 필요)?${title}\\d`) })

beforeEach(async () => {
  await i18n.changeLanguage("ko")
  vi.mocked(tmdb.tmdbNodeMeta).mockImplementation((_p, _v, ids) =>
    Promise.resolve(
      ids.map((id) => {
        if (id === 1) return nodeMeta({ nodeId: 1, state: "linked", origin: "auto", mediaType: "tv", tmdbId: 1, title: "The Forest", year: 2017, posterImageId: IMG })
        if (id === 2) return nodeMeta({ nodeId: 2, state: "review", origin: "auto", mediaType: "tv", tmdbId: 2, title: "Squid Game", year: 2021 })
        return nodeMeta({ nodeId: id })
      }),
    ),
  )
})
afterEach(() => {
  vi.restoreAllMocks()
  vi.clearAllMocks()
  vi.unstubAllGlobals()
})

describe("library group trees — TMDB posters (one tree)", () => {
  it("T-ui-tmdb-15 [Business rule] a group with a single series tree whose metaSource is tmdb shows posters and the review badge on that tree", async () => {
    // Arrange + Act
    await setup([tree(SERIES_MAPPER, "시리즈", "tmdb")])
    const series = groupsRegion()
    await waitFor(() => rowOf(series, "비밀의 숲"))
    // Assert: 소제목 없음, 포스터(지연 로딩) + 확인 필요 배지
    expect(within(groupsRegion()).queryByRole("heading", { name: "시리즈" })).not.toBeInTheDocument()
    const forest = await waitFor(() => {
      const row = rowOf(series, "비밀의 숲")
      expect(within(row).getByTestId("tmdb-poster")).toBeInTheDocument()
      return row
    })
    expect(within(forest).getByTestId("tmdb-poster")).toHaveAttribute("loading", "lazy")
    expect(within(rowOf(series, "오징어 게임")).getByRole("img", { name: "TMDB 확인 필요" })).toBeInTheDocument()
    expect(screen.getAllByRole("img", { name: "TMDB 확인 필요" })).toHaveLength(1)
  })

  it("T-ui-tmdb-15b [Boundary] tmdb_node_meta is asked once for the single tree (its plugin and provider, first-level ids in order)", async () => {
    // Arrange + Act
    await setup([tree(SERIES_MAPPER, "시리즈", "tmdb")])
    await waitFor(() => rowOf(groupsRegion(), "비밀의 숲"))
    // Assert
    await waitFor(() => expect(tmdb.tmdbNodeMeta).toHaveBeenCalled())
    expect(vi.mocked(tmdb.tmdbNodeMeta).mock.calls).toEqual([[SERIES_MAPPER, "series", [1, 2, 3]]])
  })

  it("T-ui-tmdb-15c [Boundary] a single series tree with metaSource null (no consent / not granted) shows plain nodes with no poster, badge, or TMDB request", async () => {
    // Arrange + Act
    await setup([tree(SERIES_MAPPER, "시리즈", null)])
    const series = groupsRegion()
    await waitFor(() => rowOf(series, "비밀의 숲"))
    // Assert: 노드는 그대로 보이고 TMDB 요소는 없다
    expect(rowOf(series, "비밀의 숲")).toHaveAttribute("title", "비밀의 숲")
    expect(within(series).queryByTestId("tmdb-poster")).not.toBeInTheDocument()
    expect(within(series).queryByRole("img", { name: "TMDB 확인 필요" })).not.toBeInTheDocument()
    expect(tmdb.tmdbNodeMeta).not.toHaveBeenCalled()
  })

  it("T-ui-tmdb-15d [Business rule] a user-installed second tree stays a separate section; posters appear only in the tree whose metaSource is tmdb", async () => {
    // Arrange + Act
    await setup([tree(SERIES_MAPPER, "시리즈", null), tree(TMDB_MAPPER, "시리즈 (TMDB)", "tmdb")])
    const plain = await within(groupsRegion()).findByRole("region", { name: "시리즈" })
    const withTmdb = within(groupsRegion()).getByRole("region", { name: "시리즈 (TMDB)" })
    // Assert
    await waitFor(() => expect(within(rowOf(withTmdb, "비밀의 숲")).getByTestId("tmdb-poster")).toBeInTheDocument())
    expect(within(plain).queryByTestId("tmdb-poster")).not.toBeInTheDocument()
    expect(vi.mocked(tmdb.tmdbNodeMeta).mock.calls).toEqual([[TMDB_MAPPER, "series", [1, 2, 3]]])
  })
})
