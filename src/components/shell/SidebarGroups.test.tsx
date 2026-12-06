// Categories: Happy (T-ui-libgrp-05, 11, 12) / Business rule (06 one-vs-many trees, 09 out-of-scope gate, 10 plugin off, 14 no groups) / External (15 load error)
import { screen, waitFor, within } from "@testing-library/react"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { MOCK_STRUCT_PLUGIN } from "@/lib/api/mock-struct"
import type { PluginInfo } from "@/lib/ipc-contract-plugin"
import { DEFAULT_FILTERS, DEFAULT_SORT, useSearchStore } from "@/stores"
import { groupsRegion, libNav, setupGroups } from "@/test/libraryGroups"

vi.mock("@/lib/ipc-plugin", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/ipc-plugin")>()),
  pluginList: vi.fn(),
  onPluginChanged: vi.fn(() => Promise.resolve(() => undefined)),
  onStructChanged: vi.fn(() => Promise.resolve(() => undefined)),
  pluginContributions: vi.fn(() => Promise.resolve({ menuItems: [], exportProviders: [] })),
}))
import * as ipc from "@/lib/ipc-plugin"

const P = MOCK_STRUCT_PLUGIN

function plugin(scope: PluginInfo["scope"]): PluginInfo {
  return { id: P, scope, enabled: true } as unknown as PluginInfo
}

beforeEach(() => {
  vi.mocked(ipc.pluginList).mockResolvedValue([plugin({ mode: "all" })])
})
afterEach(() => {
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe("library sidebar groups", () => {
  it("T-ui-libgrp-05 [Happy] the group section lists name, count and order; the name opens the group view and the chevron expands it", async () => {
    // Arrange
    const { api, user } = await setupGroups({ groups: [["TV", [2]], ["영화", [1, 3]]] })
    const groups = await api.libraryGroupsList()
    // Assert: 순서·이름·건수
    const tv = await within(groupsRegion()).findByRole("button", { name: /^TV\d/ })
    const movie = within(groupsRegion()).getByRole("button", { name: /^영화\d/ })
    expect(tv.compareDocumentPosition(movie) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
    // 숫자 = 시리즈 수(구성 트리 1단 노드 합계), 파일 수는 툴팁 — 접힌 그룹도 숫자 때문에 트리를 조회한다
    const fmt = (n: number) => new Intl.NumberFormat("ko-KR").format(n)
    const seriesCount = (await api.structTrees(groups[0].groupId)).reduce((n, x) => n + x.rootCount, 0)
    expect(seriesCount).toBeGreaterThan(0)
    expect(tv).toHaveTextContent(fmt(seriesCount))
    expect(within(tv).getByTitle(`시리즈 ${fmt(seriesCount)}개 · 파일 ${fmt(groups[0].assetCount)}개`)).toBeInTheDocument()
    const spy = vi.spyOn(api, "structTrees")
    // Act: 이름 클릭 → 그룹 보기
    await user.click(tv)
    // Assert
    expect(useSearchStore.getState().view).toEqual({ kind: "group", groupId: groups[0].groupId })
    expect(tv).toHaveAttribute("aria-current", "true")
    // Act: 펼치기
    await user.click(within(groupsRegion()).getByRole("button", { name: "TV 펼치기", expanded: false }))
    // Assert: 다시 조회해도 이 그룹의 트리만 (다른 그룹 트리를 건드리지 않는다)
    expect(await within(groupsRegion()).findByRole("button", { name: /^브레이킹 배드\d/ })).toBeInTheDocument()
    expect(spy.mock.calls.some((c) => c[0] === groups[0].groupId)).toBe(true)
    expect(spy.mock.calls.filter((c) => c[0] != null).every((c) => c[0] === groups[0].groupId)).toBe(true)
    expect(within(groupsRegion()).getByRole("button", { name: "TV 접기", expanded: true })).toBeInTheDocument()
  })

  it("T-ui-libgrp-06 [Business rule] one structure shows its nodes directly, two structures get separate regions without visible sub-headings; node clicks select the group-scoped view and highlight only that tree", async () => {
    // Arrange: 그룹 TV = 구성 1개(tv), 그룹 영화 = 구성 2개
    const { api, user } = await setupGroups({ groups: [["TV", [2]], ["영화", [2]]] })
    const real = api.structTrees.bind(api)
    vi.spyOn(api, "structTrees").mockImplementation(async (gid) => (gid === 1 ? (await real(gid)).filter((t) => t.providerId === "tv") : real(gid)))
    // Act
    await user.click(await within(groupsRegion()).findByRole("button", { name: "TV 펼치기" }))
    const tvNode = await within(groupsRegion()).findByRole("button", { name: /^브레이킹 배드\d/ })
    // Assert: 소제목 없음
    expect(within(groupsRegion()).queryByRole("heading", { name: "TV 시리즈" })).not.toBeInTheDocument()
    // Act: 노드 클릭 → 그룹 안 구성 노드 보기
    await user.click(tvNode)
    expect(useSearchStore.getState().view).toMatchObject({ kind: "structNode", pluginId: P, providerId: "tv", groupId: 1 })
    expect(tvNode).toHaveAttribute("aria-current", "true")
    // Act: 구성 2개인 그룹
    await user.click(within(groupsRegion()).getByRole("button", { name: "영화 펼치기" }))
    // Assert: 구성 region 2개, 보이는 소제목은 없음
    expect(await within(groupsRegion()).findByRole("region", { name: "TV 시리즈" })).toBeInTheDocument()
    expect(within(groupsRegion()).getByRole("region", { name: "영화 시리즈" })).toBeInTheDocument()
    expect(within(groupsRegion()).queryByRole("heading", { name: "TV 시리즈" })).not.toBeInTheDocument()
    expect(within(groupsRegion()).queryByRole("heading", { name: "영화 시리즈" })).not.toBeInTheDocument()
  })

  it("T-ui-libgrp-09 [Business rule] the out-of-scope note appears only when the plugin scope is folders and a visible linked folder is outside it", async () => {
    // Arrange: 적용 범위 = 폴더 1 만, 그룹 = 폴더 1·2
    vi.mocked(ipc.pluginList).mockResolvedValue([plugin({ mode: "folders", folderIds: [1] })])
    const { user } = await setupGroups({ groups: [["TV", [1, 2]]] })
    // Act
    await user.click(await within(groupsRegion()).findByRole("button", { name: "TV 펼치기" }))
    // Assert: 게이트 ON
    expect(await within(groupsRegion()).findByText("시리즈 맵핑 적용 범위 밖 폴더 1개는 분류되지 않습니다.")).toBeInTheDocument()
  })

  it("T-ui-libgrp-09b [Business rule] no note when the scope is all, or when the outside folder is hidden (gate OFF)", async () => {
    // Arrange: 범위 = 전체
    const first = await setupGroups({ groups: [["TV", [1, 2]]] })
    await first.user.click(await within(groupsRegion()).findByRole("button", { name: "TV 펼치기" }))
    await within(groupsRegion()).findByRole("button", { name: /^브레이킹 배드\d/ })
    // Assert
    await waitFor(() => expect(ipc.pluginList).toHaveBeenCalled())
    expect(within(groupsRegion()).queryByText(/적용 범위 밖/)).not.toBeInTheDocument()
  })

  it("T-ui-libgrp-09c [Business rule] a hidden folder outside the scope is not counted", async () => {
    // Arrange: 범위 = 폴더 1 만, 그룹 = 폴더 1·2, 폴더 2 는 숨김
    vi.mocked(ipc.pluginList).mockResolvedValue([plugin({ mode: "folders", folderIds: [1] })])
    const { user } = await setupGroups({ groups: [["TV", [1, 2]]], prepare: (api) => api.setFolderHidden(2, true).then(() => undefined) })
    // Act
    await user.click(await within(groupsRegion()).findByRole("button", { name: "TV 펼치기" }))
    await within(groupsRegion()).findByRole("button", { name: /^브레이킹 배드\d|^확인 필요\d|^분류되지 않음\d/ })
    // Assert
    expect(within(groupsRegion()).queryByText(/적용 범위 밖/)).not.toBeInTheDocument()
  })

  it("T-ui-libgrp-10 [Business rule] with no structure plugin the group shows a hint but its gallery is still reachable", async () => {
    // Arrange
    const { api, user } = await setupGroups({ groups: [["TV", [2]]] })
    vi.spyOn(api, "structTrees").mockResolvedValue([])
    // Act
    await user.click(await within(groupsRegion()).findByRole("button", { name: "TV 펼치기" }))
    // Assert
    expect(await within(groupsRegion()).findByText("시리즈 등 구성 플러그인을 켜면 이 그룹을 묶어서 보여 줍니다.")).toBeInTheDocument()
    await user.click(within(groupsRegion()).getByRole("button", { name: /^TV\d/ }))
    expect(useSearchStore.getState().view).toEqual({ kind: "group", groupId: 1 })
  })

  it("T-ui-libgrp-10b [Boundary] a group without linked folders shows the notice and a button that opens the edit dialog", async () => {
    // Arrange
    const { user } = await setupGroups({ groups: [["빈 그룹", []]] })
    // Act
    await user.click(await within(groupsRegion()).findByRole("button", { name: "빈 그룹 펼치기" }))
    // Assert
    expect(within(groupsRegion()).getByText("연결된 관리 폴더가 없습니다.")).toBeInTheDocument()
    await user.click(within(groupsRegion()).getByRole("button", { name: "폴더 연결 편집" }))
    expect(await screen.findByRole("dialog", { name: "그룹 편집" })).toBeInTheDocument()
  })

  it("T-ui-libgrp-11 [Happy] move up/down are disabled at the ends and send the swapped permutation to reorder", async () => {
    // Arrange
    const { api, user } = await setupGroups({ groups: [["A", [1]], ["B", [2]], ["C", [3]]] })
    const reorder = vi.spyOn(api, "libraryGroupReorder")
    // Act + Assert: 첫 그룹은 위로 비활성
    await user.click(await within(groupsRegion()).findByRole("button", { name: "A 메뉴" }))
    expect(await screen.findByRole("menuitem", { name: "위로" })).toHaveAttribute("aria-disabled", "true")
    await user.click(screen.getByRole("menuitem", { name: "아래로" }))
    // Assert
    await waitFor(() => expect(reorder).toHaveBeenCalledWith([2, 1, 3]))
    await waitFor(() => {
      const names = within(groupsRegion())
        .getAllByRole("button", { name: /^[ABC]\d/ })
        .map((b) => b.textContent?.[0])
      expect(names).toEqual(["B", "A", "C"])
    })
    // 마지막 그룹은 아래로 비활성
    await user.click(within(groupsRegion()).getByRole("button", { name: "C 메뉴" }))
    expect(await screen.findByRole("menuitem", { name: "아래로" })).toHaveAttribute("aria-disabled", "true")
  })

  it("T-ui-libgrp-12 [Happy] delete asks in an AlertDialog, deletes only the group, and a viewed group falls back to 전체", async () => {
    // Arrange
    const { api, user } = await setupGroups({ groups: [["TV", [2]]] })
    const totalBefore = (await api.searchAssets({ query: "", filters: DEFAULT_FILTERS, sort: DEFAULT_SORT, limit: 1, cursor: null })).total
    const del = vi.spyOn(api, "libraryGroupDelete")
    await user.click(await within(groupsRegion()).findByRole("button", { name: /^TV\d/ }))
    expect(useSearchStore.getState().view).toEqual({ kind: "group", groupId: 1 })
    // Act
    await user.click(within(groupsRegion()).getByRole("button", { name: "TV 메뉴" }))
    await user.click(await screen.findByRole("menuitem", { name: "삭제" }))
    const dialog = await screen.findByRole("alertdialog", { name: "그룹 삭제" })
    expect(within(dialog).getByText("'TV' 그룹만 삭제되며 폴더·파일은 그대로입니다.")).toBeInTheDocument()
    expect(del).not.toHaveBeenCalled()
    await user.click(within(dialog).getByRole("button", { name: "삭제" }))
    // Assert
    await waitFor(() => expect(del).toHaveBeenCalledWith(1))
    await waitFor(() => expect(useSearchStore.getState().view).toEqual({ kind: "all" }))
    await waitFor(() => expect(within(groupsRegion()).queryByRole("button", { name: /^TV\d/ })).not.toBeInTheDocument())
    // 미디어는 그대로 — 그룹만 지워진다
    expect((await api.searchAssets({ query: "", filters: DEFAULT_FILTERS, sort: DEFAULT_SORT, limit: 1, cursor: null })).total).toBe(totalBefore)
  })

  it("T-ui-libgrp-17 [Business rule] (U4 c) no global structure tree is rendered with zero groups", async () => {
    // Arrange + Act: 그룹 0개
    await setupGroups()
    // Assert
    expect(within(groupsRegion()).getByRole("button", { name: "그룹 만들기" })).toBeInTheDocument()
    expect(await within(libNav()).findByRole("button", { name: /^전체 미디어/ })).toBeInTheDocument()
    // 구성 조회 결과가 와도 사이드바에는 구성 region·구분선이 없다
    expect(within(libNav()).queryByRole("region", { name: /시리즈/ })).not.toBeInTheDocument()
    expect(within(libNav()).queryByRole("separator")).not.toBeInTheDocument()
  })

  it("T-ui-libgrp-17b [Business rule] with groups the global trees stay absent; structures appear only inside an expanded group", async () => {
    // Arrange
    const { user } = await setupGroups({ groups: [["TV", [2]]] })
    // Assert: 접힌 상태 — 구성 region 없음
    await within(groupsRegion()).findByRole("button", { name: "TV 펼치기" })
    expect(within(libNav()).queryByRole("region", { name: /시리즈/ })).not.toBeInTheDocument()
    // Act: 펼치면 그룹 안에만 나타난다
    await user.click(within(groupsRegion()).getByRole("button", { name: "TV 펼치기" }))
    expect(await within(groupsRegion()).findByRole("region", { name: "TV 시리즈" })).toBeInTheDocument()
    expect(within(libNav()).getAllByRole("region", { name: "TV 시리즈" })).toHaveLength(1)
  })

  it("T-ui-libgrp-15 [External] a failing group list shows an inline error and the rest of the library panel still works", async () => {
    // Arrange
    const { api } = await setupGroups({
      prepare: (api) => void vi.spyOn(api, "libraryGroupsList").mockRejectedValue({ code: "internal", message: "boom" }),
    })
    // Assert
    expect(await within(groupsRegion()).findByRole("alert")).toHaveTextContent("그룹을 불러오지 못했습니다.")
    expect(within(libNav()).getByRole("button", { name: /^전체 미디어/ })).toBeInTheDocument()
    expect(api.libraryGroupsList).toHaveBeenCalled()
  })
})
