// Categories: Business rule (T-ui-tmdb-15 two trees in one group, posters only in the TMDB tree) / Boundary (15b only TMDB tree asks tmdb_node_meta; 15c single TMDB tree has no heading but keeps posters)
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
  pluginId, providerId: "series", title, pluginName: title, maxDepth: 2, classified: 3, unclassified: 0, review: 0, unprocessed: 0, excludedBy: [], metaSource,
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

describe("library group trees — TMDB posters", () => {
  it("T-ui-tmdb-15 [Business rule] a group with series-mapper and tmdb-mapper shows two sections with distinct names; posters and the review badge appear only in the TMDB tree", async () => {
    // Arrange + Act
    await setup([tree(SERIES_MAPPER, "시리즈", null), tree(TMDB_MAPPER, "시리즈 (TMDB)", "tmdb")])
    const plain = await within(groupsRegion()).findByRole("region", { name: "시리즈" })
    const withTmdb = within(groupsRegion()).getByRole("region", { name: "시리즈 (TMDB)" })
    // Assert: 소제목이 서로 다르다
    expect(within(groupsRegion()).getByRole("heading", { name: "시리즈" })).toBeInTheDocument()
    expect(within(groupsRegion()).getByRole("heading", { name: "시리즈 (TMDB)" })).toBeInTheDocument()
    // TMDB 트리: 포스터(지연 로딩) + 확인 필요 배지
    const forest = await waitFor(() => {
      const row = rowOf(withTmdb, "비밀의 숲")
      expect(within(row).getByTestId("tmdb-poster")).toBeInTheDocument()
      return row
    })
    expect(within(forest).getByTestId("tmdb-poster")).toHaveAttribute("loading", "lazy")
    expect(within(rowOf(withTmdb, "오징어 게임")).getByRole("img", { name: "TMDB 확인 필요" })).toBeInTheDocument()
    // series-mapper 트리: 같은 이름의 노드라도 포스터·배지 없음
    expect(within(plain).queryByTestId("tmdb-poster")).not.toBeInTheDocument()
    expect(within(plain).queryByRole("img", { name: "TMDB 확인 필요" })).not.toBeInTheDocument()
    expect(rowOf(plain, "비밀의 숲")).toHaveAttribute("title", "비밀의 숲")
    expect(screen.getAllByRole("img", { name: "TMDB 확인 필요" })).toHaveLength(1)
  })

  it("T-ui-tmdb-15b [Boundary] tmdb_node_meta is asked only for the TMDB tree (its plugin and provider, first-level ids in order)", async () => {
    // Arrange + Act
    await setup([tree(SERIES_MAPPER, "시리즈", null), tree(TMDB_MAPPER, "시리즈 (TMDB)", "tmdb")])
    await within(groupsRegion()).findByRole("region", { name: "시리즈 (TMDB)" })
    // Assert
    await waitFor(() => expect(tmdb.tmdbNodeMeta).toHaveBeenCalled())
    expect(vi.mocked(tmdb.tmdbNodeMeta).mock.calls).toEqual([[TMDB_MAPPER, "series", [1, 2, 3]]])
  })

  it("T-ui-tmdb-15c [Boundary] a group with only the TMDB tree shows no sub-heading but still shows the posters", async () => {
    // Arrange + Act
    await setup([tree(TMDB_MAPPER, "시리즈 (TMDB)", "tmdb")])
    // Assert
    await waitFor(() => expect(within(rowOf(groupsRegion(), "비밀의 숲")).getByTestId("tmdb-poster")).toBeInTheDocument())
    expect(within(groupsRegion()).queryByRole("heading", { name: "시리즈 (TMDB)" })).not.toBeInTheDocument()
  })
})
