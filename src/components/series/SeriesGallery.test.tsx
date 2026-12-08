// Categories: Happy (T-ui-series-01·03·04·05·09·12) / Business rule (02 sidebar count, 06 virtual cards, 07 card image, 15 invalidation) / Boundary (08 pagination, 10 empty) / External (11 error)
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react"
import { afterEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { MOCK_STRUCT_PLUGIN } from "@/lib/api/mock-struct"
import type { UiApi } from "@/lib/api"
import type { StructSeriesItem, StructTreeInfo } from "@/lib/ipc-contract-plugin"
import type { TmdbNodeMeta } from "@/lib/ipc-tmdb"
import { useSearchStore } from "@/stores"
import { groupsRegion, setupGroups } from "@/test/libraryGroups"
import { tmdbRef, TMDB_PLUGIN } from "@/test/tmdb"

vi.mock("@/lib/ipc-plugin", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/ipc-plugin")>()),
  pluginList: vi.fn(() => Promise.resolve([])),
  onPluginChanged: vi.fn(() => Promise.resolve(() => undefined)),
  onStructChanged: vi.fn(() => Promise.resolve(() => undefined)),
  pluginContributions: vi.fn(() => Promise.resolve({ menuItems: [], exportProviders: [] })),
}))
vi.mock("@/lib/ipc-tmdb", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/ipc-tmdb")>()),
  tmdbNodeMeta: vi.fn(() => Promise.resolve([])),
  onTmdbChanged: vi.fn(() => Promise.resolve(() => undefined)),
}))
import * as tmdb from "@/lib/ipc-tmdb"

const P = MOCK_STRUCT_PLUGIN
const fmt = (n: number) => new Intl.NumberFormat("ko-KR").format(n)

afterEach(() => {
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

const seriesBox = () => screen.findByRole("listbox", { name: "시리즈 목록" })
const openGroup = async (user: { click: (e: Element) => Promise<void> }, name: string) => user.click(await within(groupsRegion()).findByRole("button", { name: new RegExp(`^${name}[0-9,]*$`) }))

function item(i: number, over: Partial<StructSeriesItem> = {}): StructSeriesItem {
  return { pluginId: P, providerId: "tv", nodeId: 100 + i, title: `시리즈 ${String(i).padStart(3, "0")}`, count: i + 1, coverAssetId: null, enrichments: [], ...over }
}

/** 시리즈 목록을 직접 정한다 — 블록(커서)·구간을 갖춘 가짜 응답 */
function stubSeries(api: UiApi, all: StructSeriesItem[]) {
  const page = vi.spyOn(api, "structGroupSeries").mockImplementation(async (_g, cursor, limit) => {
    const start = cursor === null ? 0 : Number(cursor.slice(4))
    const end = Math.min(all.length, start + limit)
    return { items: all.slice(start, end), nextCursor: end < all.length ? `sr1:${end}` : null, total: all.length }
  })
  vi.spyOn(api, "structGroupSeriesIndex").mockResolvedValue({ total: all.length, generation: 1, kind: "initial", sections: all.length ? [{ key: "ㅅ", label: null, count: all.length }] : [] })
  return page
}

describe("group series grid", () => {
  it("T-ui-series-01 [Happy] the sidebar number is the sum of rootCount across the group's structures, with the file count in the tooltip", async () => {
    // Arrange: 구성 2개의 rootCount 를 3·4 로 고정
    const { api } = await setupGroups({
      groups: [["TV", [1, 2, 3]]],
      prepare: (a) => {
        const real = a.structTrees.bind(a)
        vi.spyOn(a, "structTrees").mockImplementation(async (g) => (await real(g)).map((t, i): StructTreeInfo => ({ ...t, rootCount: i === 0 ? 3 : 4 })))
      },
    })
    const group = (await api.libraryGroupsList())[0]
    // Assert
    const row = await within(groupsRegion()).findByRole("button", { name: /^TV7$/ })
    expect(within(row).getByTitle(`시리즈 7개 · 파일 ${fmt(group.assetCount)}개`)).toHaveTextContent("7")
  })

  it("T-ui-series-02 [Business rule] while the structures load or fail the number is left blank instead of falling back to the file count", async () => {
    // Arrange: 첫 그룹은 영원히 로딩, 둘째 그룹은 오류
    const { api } = await setupGroups({
      groups: [["TV", [2]], ["영화", [1]]],
      prepare: (a) => {
        const real = a.structTrees.bind(a)
        vi.spyOn(a, "structTrees").mockImplementation((g) => {
          const id = g ?? null
          if (id === 1) return new Promise(() => undefined)
          if (id === 2) return Promise.reject(new Error("boom"))
          return real(g)
        })
      },
    })
    const groups = await api.libraryGroupsList()
    // Assert: 이름만 — 숫자(시리즈 수도, 파일 수도) 없음
    const tv = await within(groupsRegion()).findByRole("button", { name: "TV" })
    const movie = within(groupsRegion()).getByRole("button", { name: "영화" })
    await new Promise((r) => setTimeout(r, 50))
    expect(tv).toHaveTextContent(/^TV$/)
    expect(movie).toHaveTextContent(/^영화$/)
    expect(groups.every((g) => g.assetCount > 0)).toBe(true)
  })

  it("T-ui-series-03 [Happy] clicking a group shows the series grid (cards + index rail), not the file gallery, and sends no asset search", async () => {
    // Arrange
    const { api, user } = await setupGroups({ groups: [["TV", [1, 2, 3]]] })
    const search = vi.spyOn(api, "searchAssets")
    const searchIndex = vi.spyOn(api, "searchIndex")
    const group = (await api.libraryGroupsList())[0]
    const all = (await api.structGroupSeries(group.groupId, null, 200)).items
    // Act
    await openGroup(user, "TV")
    // Assert
    const box = await seriesBox()
    const cards = await within(box).findAllByRole("option")
    expect(cards.length).toBeGreaterThanOrEqual(all.length)
    expect(within(box).getByRole("option", { name: new RegExp(`^${all[0].title}, 파일`) })).toBeInTheDocument()
    expect(screen.queryByRole("listbox", { name: "미디어 목록" })).not.toBeInTheDocument()
    expect(await screen.findByRole("scrollbar", { name: "목차 · 스크롤 위치" })).toBeInTheDocument()
    expect(screen.getByRole("navigation", { name: "그룹 경로" })).toHaveTextContent(`· 시리즈 ${fmt(all.length)}개`)
    expect(search).not.toHaveBeenCalled()
    expect(searchIndex).not.toHaveBeenCalled()
  })

  it("T-ui-series-04 [Happy] the 시리즈 | 모든 파일 toggle switches to the file gallery and back; the file view keeps today's group search", async () => {
    // Arrange
    const { api, user } = await setupGroups({ groups: [["TV", [1, 2, 3]]] })
    const group = (await api.libraryGroupsList())[0]
    await openGroup(user, "TV")
    await seriesBox()
    // Act: 모든 파일
    await user.click(screen.getByRole("radio", { name: "모든 파일" }))
    // Assert: 파일 갤러리 + 기존 파일 수 머리글, 같은 위치에 전환이 남아 있다
    expect(await screen.findByRole("listbox", { name: "미디어 목록" })).toBeInTheDocument()
    expect(screen.queryByRole("listbox", { name: "시리즈 목록" })).not.toBeInTheDocument()
    expect(useSearchStore.getState().view).toEqual({ kind: "group", groupId: group.groupId, mode: "files" })
    expect(screen.getByRole("navigation", { name: "그룹 경로" })).toHaveTextContent(`· ${fmt(group.assetCount)}개`)
    expect(screen.getByRole("radio", { name: "모든 파일" })).toHaveAttribute("aria-checked", "true")
    // Act: 시리즈
    await user.click(screen.getByRole("radio", { name: "시리즈" }))
    // Assert
    expect(await seriesBox()).toBeInTheDocument()
    expect(useSearchStore.getState().view).toEqual({ kind: "group", groupId: group.groupId })
  })

  it("T-ui-series-05 [Happy] a series card opens that node as a group-scoped structure view", async () => {
    // Arrange
    const { api, user } = await setupGroups({ groups: [["TV", [1, 2, 3]]] })
    const group = (await api.libraryGroupsList())[0]
    const first = (await api.structGroupSeries(group.groupId, null, 200)).items[0]
    await openGroup(user, "TV")
    // Act
    await user.click(await within(await seriesBox()).findByRole("option", { name: new RegExp(`^${first.title}, 파일`) }))
    // Assert
    expect(useSearchStore.getState().view).toEqual({ kind: "structNode", pluginId: first.pluginId, providerId: first.providerId, node: first.nodeId, groupId: group.groupId })
  })

  it("T-ui-series-06 [Business rule] 분류되지 않음·확인 필요 cards end the grid only when their counts are above zero and open the first structure that has them", async () => {
    // Arrange: 구성 2개 — "분류되지 않음" 은 둘째에만, "확인 필요" 는 없음
    const base = (providerId: string, over: Partial<StructTreeInfo>): StructTreeInfo =>
      ({ pluginId: P, providerId, title: providerId, classified: 5, review: 0, unclassified: 0, unprocessed: 0, rootCount: 2, ...over }) as StructTreeInfo
    const { api, user } = await setupGroups({
      groups: [["TV", [1, 2, 3]]],
      prepare: (a) => {
        vi.spyOn(a, "structTrees").mockImplementation(async (g) => (g == null ? [] : [base("tv", {}), base("movies", { unclassified: 7 })]))
        stubSeries(a, [item(1), item(2)])
      },
    })
    const group = (await api.libraryGroupsList())[0]
    await openGroup(user, "TV")
    const box = await seriesBox()
    // Assert: 가상 카드 1개 (건수 있는 것만)
    const card = await within(box).findByRole("option", { name: "분류되지 않음, 파일 7개" })
    expect(within(box).queryByRole("option", { name: /^확인 필요/ })).not.toBeInTheDocument()
    expect(within(box).getAllByRole("option")).toHaveLength(3)
    // Act
    await user.click(card)
    // Assert: 건수가 있는 첫 구성(movies)의 가상 노드
    expect(useSearchStore.getState().view).toEqual({ kind: "structNode", pluginId: P, providerId: "movies", node: "unclassified", groupId: group.groupId })
  })

  it("T-ui-series-07 [Business rule] a linked TMDB node shows its poster, others the cover thumbnail, and a null cover falls back to an icon", async () => {
    // Arrange: 3장 — linked(포스터), tmdb 지만 미연결 → 대표 썸네일, 표지 없음 → 아이콘
    const linked = item(1, { enrichments: [tmdbRef()], coverAssetId: 11 })
    const unlinked = item(2, { enrichments: [tmdbRef()], coverAssetId: 12 })
    const bare = item(3, { coverAssetId: null })
    const meta = (nodeId: number, state: TmdbNodeMeta["state"], poster: string | null): TmdbNodeMeta =>
      ({ nodeId, state, origin: "auto", mediaType: "tv", tmdbId: nodeId, title: null, originalTitle: null, year: null, posterImageId: poster, pending: false, season: null })
    vi.mocked(tmdb.tmdbNodeMeta).mockResolvedValue([meta(linked.nodeId, "linked", "a".repeat(32)), meta(unlinked.nodeId, "unlinked", null)])
    const { user } = await setupGroups({ groups: [["TV", [1, 2, 3]]], prepare: (a) => void stubSeries(a, [linked, unlinked, bare]) })
    await openGroup(user, "TV")
    const box = await seriesBox()
    // Assert: 한 번에 묶어 조회(구성·블록 1회)하고 연결된 것만 포스터
    const cardOf = (it: StructSeriesItem) => within(box).findByRole("option", { name: new RegExp(`^${it.title}, 파일`) })
    expect(await within(await cardOf(linked)).findByTestId("tmdb-poster")).toBeInTheDocument()
    expect(within(await cardOf(linked)).queryByTestId("series-cover")).not.toBeInTheDocument()
    expect(within(await cardOf(unlinked)).getByTestId("series-cover")).toBeInTheDocument()
    expect(within(await cardOf(unlinked)).queryByTestId("tmdb-poster")).not.toBeInTheDocument()
    const bareCard = await cardOf(bare)
    expect(within(bareCard).queryByTestId("series-cover")).not.toBeInTheDocument()
    expect(within(bareCard).queryByTestId("tmdb-poster")).not.toBeInTheDocument()
    expect(vi.mocked(tmdb.tmdbNodeMeta)).toHaveBeenCalledTimes(1)
    expect(vi.mocked(tmdb.tmdbNodeMeta)).toHaveBeenCalledWith(P, "tv", [linked.nodeId, unlinked.nodeId])
  })

  it("T-ui-enrich-03c [Business rule] the card poster URL uses the enrichment plugin id, not the node owner", async () => {
    // Arrange: 노드 소유자 = P(series-mapper), 보강 = app.velio.tmdb
    const linked = item(1, { enrichments: [tmdbRef()], coverAssetId: 11 })
    vi.mocked(tmdb.tmdbNodeMeta).mockResolvedValue([{ nodeId: linked.nodeId, state: "linked", origin: "auto", mediaType: "tv", tmdbId: 1, title: null, originalTitle: null, year: null, posterImageId: "a".repeat(32), pending: false, season: null }])
    const { user } = await setupGroups({ groups: [["TV", [1, 2, 3]]], prepare: (a) => void stubSeries(a, [linked]) })
    await openGroup(user, "TV")
    const box = await seriesBox()
    // Act
    const poster = await within(await within(box).findByRole("option", { name: /^시리즈 001, 파일/ })).findByTestId("tmdb-poster")
    // Assert
    expect(poster.getAttribute("src")).toContain(`/${TMDB_PLUGIN}/${"a".repeat(32)}`)
    expect(poster.getAttribute("src")).not.toContain(P)
  })

  it("T-ui-enrich-04c [Boundary] cards without enrichments (extension off) render once with thumbnails and ask TMDB nothing", async () => {
    // Arrange
    const a = item(1, { coverAssetId: 11 })
    const b = item(2, { coverAssetId: 12 })
    const { user } = await setupGroups({ groups: [["TV", [1, 2, 3]]], prepare: (api) => void stubSeries(api, [a, b]) })
    await openGroup(user, "TV")
    const box = await seriesBox()
    // Assert: 카드 1벌 + 썸네일, 조회 0
    expect(await within(await within(box).findByRole("option", { name: /^시리즈 001, 파일/ })).findByTestId("series-cover")).toBeInTheDocument()
    expect(within(box).getAllByRole("option", { name: /^시리즈 00[12], 파일/ })).toHaveLength(2)
    expect(tmdb.tmdbNodeMeta).not.toHaveBeenCalled()
  })

  it("T-ui-series-08 [Boundary] scrolling to the end requests the later list blocks by position, never the whole list", async () => {
    // Arrange: 250장 = 블록 3개
    const all = Array.from({ length: 250 }, (_, i) => item(i))
    let page!: ReturnType<typeof stubSeries>
    const { user } = await setupGroups({ groups: [["TV", [1, 2, 3]]], prepare: (a) => void (page = stubSeries(a, all)) })
    await openGroup(user, "TV")
    const box = await seriesBox()
    await within(box).findByRole("option", { name: /^시리즈 000, 파일/ })
    // 처음에는 뒤쪽 블록을 받지 않는다
    expect(page.mock.calls.map((c) => c[1])).not.toContain("sr1:200")
    // Act: 끝까지 휠 스크롤
    fireEvent.wheel(box, { deltaY: 1_000_000 })
    // Assert
    expect(await within(box).findByRole("option", { name: /^시리즈 249, 파일/ })).toBeInTheDocument()
    expect(page.mock.calls.map((c) => c[1])).toContain("sr1:200")
    expect(page.mock.calls.every((c) => c[2] === 100)).toBe(true)
  })

  it("T-ui-series-09 [Happy] the index rail shows the first-letter sections of the series index, same labels as the file-name rail", async () => {
    // Arrange: 라틴 + 한글 구간
    const { api, user } = await setupGroups({
      groups: [["TV", [1, 2, 3]]],
      prepare: (a) => {
        stubSeries(a, [item(1, { title: "Baksoo" }), item(2, { title: "Zebra" }), item(3, { title: "나의 아저씨" }), item(4, { title: "브레이킹 배드" })])
        vi.spyOn(a, "structGroupSeriesIndex").mockResolvedValue({
          total: 4,
          generation: 1,
          kind: "initial",
          sections: [{ key: "b", label: null, count: 1 }, { key: "z", label: null, count: 1 }, { key: "ㄴ", label: null, count: 1 }, { key: "ㅂ", label: null, count: 1 }],
        })
      },
    })
    expect(api).toBeDefined()
    await openGroup(user, "TV")
    // Assert
    const rail = await screen.findByRole("scrollbar", { name: "목차 · 스크롤 위치" })
    const ticks = await within(rail).findByTestId("rail-ticks")
    await waitFor(() => expect(ticks).toHaveTextContent("BZㄴㅂ"))
    expect(rail).toHaveAttribute("aria-valuetext", "B")
  })

  it("T-ui-series-10 [Boundary] a group with no series shows the empty state, and its action opens the file gallery", async () => {
    // Arrange
    const { user } = await setupGroups({ groups: [["TV", [1, 2, 3]]], prepare: (a) => {
        vi.spyOn(a, "structTrees").mockResolvedValue([])
        stubSeries(a, [])
      },
    })
    await openGroup(user, "TV")
    // Assert
    expect(await screen.findByText("시리즈로 묶인 항목이 없습니다")).toBeInTheDocument()
    expect(screen.queryByRole("scrollbar", { name: "목차 · 스크롤 위치" })).not.toBeInTheDocument()
    // Act
    await user.click(screen.getByRole("button", { name: "모든 파일 보기" }))
    // Assert
    expect(await screen.findByRole("listbox", { name: "미디어 목록" })).toBeInTheDocument()
    expect(useSearchStore.getState().view).toMatchObject({ kind: "group", mode: "files" })
  })

  it("T-ui-series-11 [External] a failed list shows an inline error with retry that recovers", async () => {
    // Arrange: 첫 호출만 실패
    const { user } = await setupGroups({
      groups: [["TV", [1, 2, 3]]],
      prepare: (a) => {
        stubSeries(a, [item(1)]).mockRejectedValueOnce(new Error("boom"))
      },
    })
    await openGroup(user, "TV")
    // Assert
    const alert = await screen.findByRole("alert")
    expect(alert).toHaveTextContent("검색 결과를 불러오지 못했습니다")
    // Act
    await user.click(within(alert).getByRole("button", { name: "다시 시도" }))
    // Assert
    expect(await within(await seriesBox()).findByRole("option", { name: /^시리즈 001, 파일/ })).toBeInTheDocument()
  })

  it("T-ui-series-12 [Happy] arrow keys move the active card and Enter opens it", async () => {
    // Arrange
    const { api, user } = await setupGroups({ groups: [["TV", [1, 2, 3]]] })
    const group = (await api.libraryGroupsList())[0]
    const all = (await api.structGroupSeries(group.groupId, null, 200)).items
    await openGroup(user, "TV")
    const box = await seriesBox()
    await within(box).findByRole("option", { name: new RegExp(`^${all[0].title}, 파일`) })
    act(() => box.focus())
    // Act: → → (첫 입력은 맨 위 카드에 놓이고 한 칸 더 간다), Enter
    await user.keyboard("{ArrowRight}")
    expect(box).toHaveAttribute("aria-activedescendant", "series-card-0")
    await user.keyboard("{ArrowRight}")
    expect(box).toHaveAttribute("aria-activedescendant", "series-card-1")
    await user.keyboard("{Enter}")
    // Assert
    expect(useSearchStore.getState().view).toMatchObject({ kind: "structNode", node: all[1].nodeId })
  })

  it("T-ui-series-15 [Business rule] a structure change refreshes the series list and the sidebar number", async () => {
    // Arrange
    const { api, user } = await setupGroups({ groups: [["TV", [1, 2, 3]]] })
    const group = (await api.libraryGroupsList())[0]
    await openGroup(user, "TV")
    const box = await seriesBox()
    const before = (await api.structGroupSeries(group.groupId, null, 200)).items
    const merged = before.find((x) => x.providerId === "tv")
    expect(merged).toBeDefined()
    await within(box).findByRole("option", { name: new RegExp(`^${merged?.title}, 파일`) })
    const rows = before.length
    // Act: 구성 노드 하나를 다른 노드로 합친다 (mock 이 struct-changed 를 낸다)
    const other = before.find((x) => x.providerId === "tv" && x.nodeId !== merged?.nodeId)
    await act(async () => void (await api.structMergeNode(P, "tv", other?.nodeId ?? 0, merged?.nodeId ?? 0)))
    // Assert: 목록·머리글·사이드바가 새로 받은 값
    await waitFor(() => expect(screen.getByRole("navigation", { name: "그룹 경로" })).toHaveTextContent(`· 시리즈 ${fmt(rows - 1)}개`))
    const trees = await api.structTrees(group.groupId)
    await waitFor(() => expect(within(groupsRegion()).getByRole("button", { name: /^TV\d/ })).toHaveTextContent(fmt(trees.reduce((n, x) => n + x.rootCount, 0))))
  })
})
