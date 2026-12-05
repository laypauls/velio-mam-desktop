// Categories: Happy (T-ui-struct-01, 03, 05, 07) / Boundary (04 empty/hidden, 02 collapse) / Business rule (06 unprocessed hint, 08 view guard, 09 O1 disabled search/filters) / External (10 load error)
import { act, screen, waitFor, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { createMockApi } from "@/lib/api/mock"
import { MOCK_STRUCT_PLUGIN } from "@/lib/api/mock-struct"
import type { StructTreeInfo } from "@/lib/ipc-contract-plugin"
import { useSearchStore, useViewStore } from "@/stores"
import { renderApp, stubLayout } from "@/test/layout"

vi.mock("@/lib/ipc-plugin", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/ipc-plugin")>()),
  pluginRunAll: vi.fn(),
  onPluginChanged: vi.fn(() => Promise.resolve(() => undefined)),
  onStructChanged: vi.fn(() => Promise.resolve(() => undefined)),
  pluginContributions: vi.fn(() => Promise.resolve({ menuItems: [], exportProviders: [] })),
}))
import * as ipc from "@/lib/ipc-plugin"

const P = MOCK_STRUCT_PLUGIN
const nav = () => screen.getByRole("navigation", { name: "라이브러리 탐색" })
const groupsRegion = () => within(nav()).getByRole("region", { name: "그룹" })
// 구성 트리는 그룹 안에서만 보인다 — 폴더 전체를 연결한 그룹 "모음"을 펼친 상태로 시작한다 (구성이 2개라 구성 이름 소제목 region 이 생긴다)
const tv = () => within(groupsRegion()).getByRole("region", { name: "TV 시리즈" })
const GID = 1
async function openGroup(user: ReturnType<typeof userEvent.setup>) {
  await user.click(await within(groupsRegion()).findByRole("button", { name: "모음 펼치기" }))
  await within(groupsRegion()).findByRole("region", { name: "영화 시리즈" })
}

async function setup() {
  stubLayout()
  const api = createMockApi({ count: 1500, seed: 3 })
  await api.libraryGroupCreate("모음", [1, 2, 3])
  renderApp(api)
  await within(await screen.findByRole("navigation", { name: "라이브러리 탐색" })).findByRole("region", { name: "라이브러리" })
  const user = userEvent.setup()
  await openGroup(user)
  return { api, user }
}

beforeEach(() => {
  vi.mocked(ipc.pluginRunAll).mockResolvedValue({ started: true })
})
afterEach(() => {
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe("library sidebar structure trees", () => {
  it("T-ui-struct-01 [Happy] two trees appear inside the group (sub-headings in title order, no global tree), with counts", async () => {
    // Arrange + Act
    await setup()
    // Assert
    const trees = await within(groupsRegion()).findAllByRole("region", { name: /시리즈$/ })
    expect(trees.map((r) => r.getAttribute("aria-label"))).toEqual(["TV 시리즈", "영화 시리즈"])
    expect(within(nav()).getAllByRole("region", { name: /시리즈/ })).toHaveLength(2)
    expect(await within(tv()).findByRole("button", { name: /^브레이킹 배드\d/ })).toBeInTheDocument()
    // 고정 5항목은 그대로
    expect(within(nav()).getByRole("button", { name: /^전체 미디어/ })).toBeInTheDocument()
  })

  it("T-ui-struct-02 [Boundary] collapsing the group hides its nodes and virtual rows; expanding restores them", async () => {
    const { user } = await setup()
    await within(tv()).findByRole("button", { name: /^브레이킹 배드\d/ })
    // Act
    await user.click(within(groupsRegion()).getByRole("button", { name: "모음 접기", expanded: true }))
    // Assert
    expect(within(groupsRegion()).queryByRole("button", { name: /^브레이킹 배드\d/ })).not.toBeInTheDocument()
    expect(within(groupsRegion()).queryByRole("button", { name: /^분류되지 않음/ })).not.toBeInTheDocument()
    await user.click(within(groupsRegion()).getByRole("button", { name: "모음 펼치기", expanded: false }))
    expect(await within(tv()).findByRole("button", { name: /^브레이킹 배드\d/ })).toBeInTheDocument()
  })

  it("T-ui-struct-03 [Happy] children load lazily: nothing is requested for a node until it is expanded, and the season rows then appear", async () => {
    const { api, user } = await setup()
    const spy = vi.spyOn(api, "structChildren")
    await within(tv()).findByRole("button", { name: /^브레이킹 배드\d/ })
    expect(spy.mock.calls.filter((c) => c[2] === 1)).toHaveLength(0)
    // Act
    await user.click(within(tv()).getByRole("button", { name: "브레이킹 배드 펼치기" }))
    // Assert
    expect(await within(tv()).findByRole("button", { name: /^시즌 1\d/ })).toBeInTheDocument()
    expect(spy.mock.calls.filter((c) => c[2] === 1)).toHaveLength(1)
    // 자식 없는 노드에는 펼치기 버튼이 없다
    expect(within(tv()).queryByRole("button", { name: "나의 아저씨 펼치기" })).not.toBeInTheDocument()
  })

  it("T-ui-struct-04 [Boundary] no active structure: the group shows a hint instead of trees (existing library panel unchanged)", async () => {
    // Arrange
    stubLayout()
    const api = createMockApi({ count: 50 })
    await api.libraryGroupCreate("모음", [1])
    vi.spyOn(api, "structTrees").mockResolvedValue([])
    renderApp(api)
    await within(await screen.findByRole("navigation", { name: "라이브러리 탐색" })).findByRole("region", { name: "라이브러리" })
    await userEvent.setup().click(await within(groupsRegion()).findByRole("button", { name: "모음 펼치기" }))
    // Assert
    expect(await within(groupsRegion()).findByText(/구성 플러그인을 켜면/)).toBeInTheDocument()
    expect(within(nav()).queryByRole("separator")).not.toBeInTheDocument()
    expect(within(nav()).queryByRole("region", { name: "TV 시리즈" })).not.toBeInTheDocument()
    expect(within(nav()).getByRole("button", { name: /^전체 미디어/ })).toBeInTheDocument()
  })

  it("T-ui-struct-05 [Happy] 확인 필요 and 분류되지 않음 rows show counts and open the matching virtual node; a node click selects its view, sort and breadcrumb", async () => {
    const { user } = await setup()
    // Act: 가상 노드
    await user.click(await within(tv()).findByRole("button", { name: /^확인 필요\d/ }))
    // Assert
    expect(useSearchStore.getState().view).toEqual({ kind: "structNode", pluginId: P, providerId: "tv", node: "review", groupId: GID })
    expect(useSearchStore.getState().sort).toEqual({ field: "structOrder", direction: "asc" })
    const crumb = await screen.findByRole("navigation", { name: "그룹 경로" })
    expect(within(crumb).getByText("확인 필요")).toHaveAttribute("aria-current", "page")
    // Act: 숫자 노드(시즌) — 경로
    await user.click(within(tv()).getByRole("button", { name: "브레이킹 배드 펼치기" }))
    await user.click(await within(tv()).findByRole("button", { name: /^시즌 1\d/ }))
    // Assert
    expect(useSearchStore.getState().view).toMatchObject({ kind: "structNode", node: 2, groupId: GID })
    await waitFor(() => expect(within(screen.getByRole("navigation", { name: "그룹 경로" })).getByText("시즌 1")).toHaveAttribute("aria-current", "page"))
    expect(within(screen.getByRole("navigation", { name: "그룹 경로" })).getByRole("button", { name: "브레이킹 배드" })).toBeInTheDocument()
    expect(within(tv()).getByRole("button", { name: /^시즌 1\d/ })).toHaveAttribute("aria-current", "true")
  })

  it("T-ui-struct-06 [Business rule] the unprocessed hint shows the count and 범위 내 전체 실행 runs the provider by id", async () => {
    const { user } = await setup()
    // Act
    const run = await within(tv()).findByRole("button", { name: "범위 내 전체 실행" })
    await user.click(run)
    // Assert
    expect(within(tv()).getByText(/^아직 분류되지 않은 파일이 \d+개 있습니다$/)).toBeInTheDocument()
    await waitFor(() => expect(ipc.pluginRunAll).toHaveBeenCalledWith(P, "tv"))
  })

  it("T-ui-struct-07 [Happy] the structure gallery shows cards with the plugin label chip; a review card shows the suggested path", async () => {
    const { user } = await setup()
    // Act
    await user.click(await within(tv()).findByRole("button", { name: /^확인 필요\d/ }))
    // Assert
    const chips = await screen.findAllByTestId("struct-card-extra")
    expect(chips.length).toBeGreaterThan(0)
    expect(chips[0]).toHaveTextContent("제안: 브레이킹 배드 › 시즌 1 ?")
  })

  it("T-ui-struct-08 [Business rule] the view returns to 전체 when the structure disappears or the node has no visible assets", async () => {
    const { api } = await setup()
    // Act 1: 존재하지 않는 구성
    act(() => useSearchStore.getState().setView({ kind: "structNode", pluginId: P, providerId: "gone", node: "review" }))
    await waitFor(() => expect(useSearchStore.getState().view).toEqual({ kind: "all" }))
    // Act 2: 합쳐져 사라진 노드(6 → 5) — struct_node_path 가 not_found
    act(() => useSearchStore.getState().setView({ kind: "structNode", pluginId: P, providerId: "tv", node: 6 }))
    await waitFor(() => expect(useSearchStore.getState().view).toEqual({ kind: "all" }))
    // Act 3: 숨김 폴더로 건수가 0이 된 노드는 보기 복귀 — 모든 폴더를 숨겨 노드 0건
    await api.setFolderHidden(1, true)
    await api.setFolderHidden(2, true)
    await api.setFolderHidden(3, true)
    act(() => useSearchStore.getState().setView({ kind: "structNode", pluginId: P, providerId: "tv", node: 2 }))
    await waitFor(() => expect(useSearchStore.getState().view).toEqual({ kind: "all" }))
    // 정렬도 기억해 둔 값으로 복원된다
    expect(useSearchStore.getState().sort.field).not.toBe("structOrder")
  })

  it("T-ui-struct-09 [Business rule] (O1) in a structure view the search input is disabled with an explanation, the filter popover keeps only kind/offline/missing, and the sort control is locked", async () => {
    const { user } = await setup()
    await user.click(await within(tv()).findByRole("button", { name: /^확인 필요\d/ }))
    // Assert: 검색 입력
    const input = screen.getByRole("combobox", { name: "검색" })
    expect(input).toBeDisabled()
    expect(input.closest("[title]")).toHaveAttribute("title", expect.stringContaining("구성 보기에서는 검색을 쓸 수 없습니다"))
    // 필터
    await user.click(screen.getByRole("button", { name: "필터" }))
    const pop = await screen.findByText("구성 보기에서는 종류·오프라인·파일 없음 필터만 적용됩니다.")
    expect(pop).toBeInTheDocument()
    expect(screen.getByRole("checkbox", { name: "동영상" })).toBeInTheDocument()
    expect(screen.queryByRole("checkbox", { name: "즐겨찾기만" })).not.toBeInTheDocument()
    // 정렬: 방향 버튼 비활성
    expect(screen.getAllByRole("button", { name: /^정렬 방향/ })[0]).toBeDisabled()
    // 질의는 요청에 실리지 않는다 — 스토어에 남은 검색어가 있어도 갤러리가 invalid_input 이 되지 않는다
    expect(screen.queryByRole("alert")).not.toBeInTheDocument()
  })

  it("T-ui-struct-10 [External] a failing struct_children shows an inline error in the tree (no crash) and the other tree still renders", async () => {
    // Arrange
    stubLayout()
    const api = createMockApi({ count: 400, seed: 3 })
    await api.libraryGroupCreate("모음", [1, 2, 3])
    const real = api.structChildren.bind(api)
    vi.spyOn(api, "structChildren").mockImplementation((p, v, n, c, l, g) => (v === "tv" ? Promise.reject({ code: "plugin_disabled", message: "off" }) : real(p, v, n, c, l, g)))
    renderApp(api)
    await within(await screen.findByRole("navigation", { name: "라이브러리 탐색" })).findByRole("region", { name: "라이브러리" })
    await openGroup(userEvent.setup())
    // Assert
    expect(await within(tv()).findByRole("alert")).toHaveTextContent("구성을 불러오지 못했습니다.")
    expect(within(groupsRegion()).getByRole("region", { name: "영화 시리즈" })).toBeInTheDocument()
    void useViewStore
  })
})

describe("unclassified excluded note", () => {

  async function setupPatched(patch: (t: StructTreeInfo) => StructTreeInfo) {
    stubLayout()
    const api = createMockApi({ count: 1500, seed: 3 })
    await api.libraryGroupCreate("모음", [1, 2, 3])
    const real = api.structTrees.bind(api)
    vi.spyOn(api, "structTrees").mockImplementation(async (g) => (await real(g)).map(patch))
    renderApp(api)
    await within(await screen.findByRole("navigation", { name: "라이브러리 탐색" })).findByRole("region", { name: "라이브러리" })
    await openGroup(userEvent.setup())
    return { api, user: userEvent.setup() }
  }

  it("T-ui-struct-13 [Happy] the 분류되지 않음 view shows a role=note naming the excluding trees; no excludedBy → no note", async () => {
    // Arrange
    await setupPatched((t) => t)
    // Act
    act(() => useSearchStore.getState().setView({ kind: "structNode", pluginId: P, providerId: "movies", node: "unclassified" }))
    // Assert
    expect(await screen.findByRole("note")).toHaveTextContent("TV 시리즈에 분류된 항목은 여기에 표시하지 않습니다.")
  })

  it("T-ui-struct-13b [Boundary] excludedBy empty → no note in the 분류되지 않음 view", async () => {
    // Arrange
    await setupPatched((t) => ({ ...t, excludedBy: [] }))
    // Act
    act(() => useSearchStore.getState().setView({ kind: "structNode", pluginId: P, providerId: "movies", node: "unclassified" }))
    // Assert
    const crumb = await screen.findByRole("navigation", { name: "구성 경로" })
    expect(within(crumb).getByText("분류되지 않음")).toHaveAttribute("aria-current", "page")
    expect(screen.queryByRole("note")).not.toBeInTheDocument()
  })
})
