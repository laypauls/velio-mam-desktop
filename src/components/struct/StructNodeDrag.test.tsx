// Categories: Happy (T-ui-struct-drag-01 sidebar tree, 02 series grid, 07 change the preselected target) / Validation (03 sidebar rejections, 04 grid rejections) / External (05 server rejection inline) / Business rule (06 cancel, 08 ⋯ menu has no preselection, 09 drag does not open the node) / Cross-surface (10 sidebar → grid, 11 grid → sidebar) / Refresh (02)
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import { toast } from "sonner"
import i18n from "@/i18n"
import { MOCK_STRUCT_PLUGIN } from "@/lib/api/mock-struct"
import { useSearchStore } from "@/stores"
import { groupsRegion, setupGroups } from "@/test/libraryGroups"
import { STRUCT_NODE_MIME } from "./useStructNodeDrag"

vi.mock("sonner", () => ({ Toaster: () => null, toast: { error: vi.fn(), success: vi.fn(), info: vi.fn(), warning: vi.fn() } }))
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

const P = MOCK_STRUCT_PLUGIN
// mock 노드 id — tv: 1 브레이킹 배드(시즌 2·3 아래), 4 나의 아저씨, 5 오징어 게임 / movies: 10 매트릭스
const BB = 1
const SQUID = 5

/** jsdom 에 없는 DataTransfer 스텁 — types 는 setData 한 키를 따라간다 */
function dtStub(types: string[] = []) {
  const data = new Map<string, string>()
  return {
    get types() {
      return [...data.keys(), ...types]
    },
    setData: (k: string, v: string) => void data.set(k, v),
    getData: (k: string) => data.get(k) ?? "",
    effectAllowed: "",
    dropEffect: "",
  }
}
const foreign = () => dtStub(["Files"])

const drag = (el: Element) => {
  const dataTransfer = dtStub()
  fireEvent.dragStart(el, { dataTransfer })
  return dataTransfer
}
/** 드롭 가능 여부 = dragover 의 preventDefault (false 가 돌아오면 막은 것) */
const over = (el: Element, dataTransfer: ReturnType<typeof dtStub>) => !fireEvent.dragOver(el, { dataTransfer })
const drop = (el: Element, dataTransfer: ReturnType<typeof dtStub>) => fireEvent.drop(el, { dataTransfer })

const rowOf = (btn: HTMLElement): HTMLElement => {
  const row = btn.closest<HTMLElement>("div[draggable]")
  if (!row) throw new Error("no draggable row")
  return row
}
const treeRows = async (title: string) => (await within(groupsRegion()).findAllByRole("button", { name: new RegExp(`^${title}\\d`) })).map(rowOf)
const seriesBox = () => screen.findByRole("listbox", { name: "시리즈 목록" })
const card = async (title: string) => within(await seriesBox()).findByRole("option", { name: new RegExp(`^${title}, 파일`) })

/** 그룹 TV(id 1)·영화(id 2) — 둘 다 mock 구성(tv·movies)을 가진다. 사이드바는 펼친 상태, 화면은 TV 그룹의 시리즈 그리드 */
async function setup(opts: { grid?: boolean } = {}) {
  const ctx = await setupGroups({ groups: [["TV", [1, 2, 3]], ["영화", [1, 2, 3]]] })
  await ctx.user.click(await within(groupsRegion()).findByRole("button", { name: "TV 펼치기" }))
  await ctx.user.click(await within(groupsRegion()).findByRole("button", { name: "영화 펼치기" }))
  if (opts.grid !== false) await ctx.user.click(await within(groupsRegion()).findByRole("button", { name: /^TV[0-9,]*$/ }))
  return ctx
}

const dialogTitle = (name: string) => screen.findByRole("dialog", { name: `'${name}' 합치기` })

beforeEach(async () => {
  await i18n.changeLanguage("ko")
})
afterEach(() => {
  vi.restoreAllMocks()
  vi.clearAllMocks()
  vi.unstubAllGlobals()
})

describe("struct node drag-and-drop merge", () => {
  it("T-ui-struct-drag-01 [Happy] sidebar tree: drop A on B opens the merge dialog with B preselected; confirm → structMergeNode(A, B) + toast", async () => {
    // Arrange
    const { api, user } = await setup({ grid: false })
    const merge = vi.spyOn(api, "structMergeNode")
    const [from] = await treeRows("브레이킹 배드")
    const [to] = await treeRows("오징어 게임")
    // Act
    const dt = drag(from)
    expect(over(to, dt)).toBe(true)
    drop(to, dt)
    // Assert
    const dialog = await dialogTitle("브레이킹 배드")
    expect(within(dialog).getByText("대상: 오징어 게임")).toBeInTheDocument()
    expect(within(dialog).getByText(/모든 그룹에 적용됩니다/)).toBeInTheDocument()
    await user.click(within(dialog).getByRole("button", { name: "합치기" }))
    await waitFor(() => expect(merge).toHaveBeenCalledWith(P, "tv", BB, SQUID))
    await waitFor(() => expect(toast.success).toHaveBeenCalledWith("'브레이킹 배드'을(를) '오징어 게임'에 합쳤습니다."))
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument())
  })

  it("T-ui-struct-drag-02 [Happy] series grid: drop card A on card B → dialog preselected → confirm; the grid, header count and sidebar refresh without A", async () => {
    // Arrange
    const { api, user } = await setup()
    const merge = vi.spyOn(api, "structMergeNode")
    const from = await card("브레이킹 배드")
    const to = await card("오징어 게임")
    const before = screen.getByRole("navigation", { name: "그룹 경로" }).textContent
    // Act
    const dt = drag(from)
    expect(over(to, dt)).toBe(true)
    drop(to, dt)
    const dialog = await dialogTitle("브레이킹 배드")
    expect(within(dialog).getByText("대상: 오징어 게임")).toBeInTheDocument()
    await user.click(within(dialog).getByRole("button", { name: "합치기" }))
    // Assert
    await waitFor(() => expect(merge).toHaveBeenCalledWith(P, "tv", BB, SQUID))
    await waitFor(() => expect(within(screen.getByRole("listbox", { name: "시리즈 목록" })).queryByRole("option", { name: /^브레이킹 배드, 파일/ })).not.toBeInTheDocument())
    expect(screen.getByRole("navigation", { name: "그룹 경로" }).textContent).not.toBe(before)
    await waitFor(() => expect(within(groupsRegion()).queryAllByRole("button", { name: /^브레이킹 배드\d/ })).toHaveLength(0))
  })

  it("T-ui-struct-drag-03 [Validation] sidebar: different depth, itself, different structure, different group and a foreign drag (files) are not drop targets and open no dialog", async () => {
    // Arrange: 브레이킹 배드를 펼쳐 시즌(깊이 2)을 보이게 한다
    const { user } = await setup({ grid: false })
    const [bb, bbOther] = await treeRows("브레이킹 배드")
    await user.click(within(bb).getByRole("button", { name: "브레이킹 배드 펼치기" }))
    const season = rowOf(await within(groupsRegion()).findAllByRole("button", { name: /^시즌 1\d/ }).then((r) => r[0]))
    const [squid] = await treeRows("오징어 게임")
    const [matrix] = await treeRows("매트릭스")
    const cases: [string, HTMLElement, HTMLElement][] = [
      ["depth", bb, season],
      ["self", bb, bb],
      ["provider", bb, matrix],
      ["group", squid, bbOther], // 다른 그룹의 트리(깊이·구성은 같지만 노드가 다르므로 그룹 규칙만 시험하려고 같은 구성 노드를 고른다)
    ]
    for (const [, from, to] of cases) {
      // Act
      const dt = drag(from)
      // Assert
      expect(over(to, dt)).toBe(false)
      drop(to, dt)
      fireEvent.dragEnd(from)
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument()
    }
    // 외부 드래그(파일)
    const dt = foreign()
    expect(over(squid, dt)).toBe(false)
    drop(squid, dt)
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument()
  })

  it("T-ui-struct-drag-04 [Validation] grid: a card of another structure, a virtual card and a foreign drag are rejected; virtual cards cannot be dragged", async () => {
    // Arrange
    await setup()
    const bb = await card("브레이킹 배드")
    const matrix = await card("매트릭스")
    const virtual = await within(await seriesBox()).findByRole("option", { name: /^분류되지 않음, 파일/ })
    // Assert: 가상 카드는 끌 수 없다
    expect(virtual).not.toHaveAttribute("draggable")
    expect(bb).toHaveAttribute("draggable", "true")
    // Act + Assert: 다른 구성
    let dt = drag(bb)
    expect(over(matrix, dt)).toBe(false)
    drop(matrix, dt)
    // 가상 카드에 놓기
    expect(over(virtual, dt)).toBe(false)
    drop(virtual, dt)
    fireEvent.dragEnd(bb)
    // 외부 드래그
    dt = foreign()
    expect(over(await card("오징어 게임"), dt)).toBe(false)
    drop(await card("오징어 게임"), dt)
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument()
  })

  it("T-ui-struct-drag-05 [External] a server rejection (already merged / cycle) stays in the dialog as an inline alert", async () => {
    // Arrange
    const { api, user } = await setup({ grid: false })
    vi.spyOn(api, "structMergeNode").mockRejectedValueOnce({ code: "invalid_input", message: "already_merged" })
    const [from] = await treeRows("브레이킹 배드")
    const [to] = await treeRows("오징어 게임")
    // Act
    drop(to, drag(from))
    const dialog = await dialogTitle("브레이킹 배드")
    await user.click(within(dialog).getByRole("button", { name: "합치기" }))
    // Assert
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("입력값이 올바르지 않습니다")
    expect(screen.getByRole("dialog")).toBeInTheDocument()
  })

  it("T-ui-struct-drag-06 [Business rule] cancel closes the dialog without calling structMergeNode, and a later menu merge starts without the old preselection", async () => {
    // Arrange
    const { api, user } = await setup({ grid: false })
    const merge = vi.spyOn(api, "structMergeNode")
    const [from] = await treeRows("브레이킹 배드")
    const [to] = await treeRows("오징어 게임")
    drop(to, drag(from))
    const dialog = await dialogTitle("브레이킹 배드")
    // Act
    await user.click(within(dialog).getByRole("button", { name: "취소" }))
    // Assert
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument())
    expect(merge).not.toHaveBeenCalled()
    // Act: ⋯ 경로
    await user.click((await within(groupsRegion()).findAllByRole("button", { name: "브레이킹 배드 메뉴" }))[0])
    await user.click(await screen.findByRole("menuitem", { name: "다른 노드에 합치기…" }))
    // Assert
    const again = await dialogTitle("브레이킹 배드")
    expect(within(again).queryByText(/^대상:/)).not.toBeInTheDocument()
    expect(within(again).getByRole("button", { name: "합치기" })).toBeDisabled()
  })

  it("T-ui-struct-drag-07 [Happy] the user can still pick another target in the preselected dialog", async () => {
    // Arrange
    const { api, user } = await setup({ grid: false })
    const merge = vi.spyOn(api, "structMergeNode")
    const [from] = await treeRows("브레이킹 배드")
    const [to] = await treeRows("오징어 게임")
    drop(to, drag(from))
    const dialog = await dialogTitle("브레이킹 배드")
    // Act
    await user.click(await within(dialog).findByRole("radio", { name: /^나의 아저씨/ }))
    expect(within(dialog).getByRole("radio", { name: /^나의 아저씨/ })).toBeChecked()
    await user.click(within(dialog).getByRole("button", { name: "합치기" }))
    // Assert
    await waitFor(() => expect(merge).toHaveBeenCalledWith(P, "tv", BB, 4))
  })

  it("T-ui-struct-drag-08 [Business rule] the ⋯ menu path keeps working with no preselection (regression)", async () => {
    // Arrange
    const { api, user } = await setup({ grid: false })
    const merge = vi.spyOn(api, "structMergeNode")
    // Act
    await user.click((await within(groupsRegion()).findAllByRole("button", { name: "브레이킹 배드 메뉴" }))[0])
    await user.click(await screen.findByRole("menuitem", { name: "다른 노드에 합치기…" }))
    const dialog = await dialogTitle("브레이킹 배드")
    // Assert
    expect(within(dialog).queryByText(/^대상:/)).not.toBeInTheDocument()
    expect(within(dialog).getByRole("button", { name: "합치기" })).toBeDisabled()
    await user.click(await within(dialog).findByRole("radio", { name: /^오징어 게임/ }))
    await user.click(within(dialog).getByRole("button", { name: "합치기" }))
    await waitFor(() => expect(merge).toHaveBeenCalledWith(P, "tv", BB, SQUID))
  })

  it("T-ui-struct-drag-09 [Business rule] dragging and dropping a card does not open the node (view unchanged)", async () => {
    // Arrange
    await setup()
    const viewBefore = useSearchStore.getState().view
    // Act
    const dt = drag(await card("브레이킹 배드"))
    drop(await card("오징어 게임"), dt)
    // Assert
    await dialogTitle("브레이킹 배드")
    expect(useSearchStore.getState().view).toEqual(viewBefore)
  })

  it("T-ui-struct-drag-10 [Cross-surface] a sidebar node dropped on a grid card of the same group merges (from sidebar, to card)", async () => {
    // Arrange
    const { api, user } = await setup()
    const merge = vi.spyOn(api, "structMergeNode")
    const [from] = await treeRows("브레이킹 배드")
    const to = await card("오징어 게임")
    // Act
    const dt = drag(from)
    expect(over(to, dt)).toBe(true)
    drop(to, dt)
    const dialog = await dialogTitle("브레이킹 배드")
    await user.click(within(dialog).getByRole("button", { name: "합치기" }))
    // Assert
    await waitFor(() => expect(merge).toHaveBeenCalledWith(P, "tv", BB, SQUID))
  })

  it("T-ui-struct-drag-11 [Cross-surface] a grid card dropped on a sidebar node of the same group merges (from card, to sidebar)", async () => {
    // Arrange
    const { api, user } = await setup()
    const merge = vi.spyOn(api, "structMergeNode")
    const from = await card("브레이킹 배드")
    const [to] = await treeRows("오징어 게임")
    // Act
    const dt = drag(from)
    expect(over(to, dt)).toBe(true)
    await act(async () => void drop(to, dt))
    const dialog = await dialogTitle("브레이킹 배드")
    await user.click(within(dialog).getByRole("button", { name: "합치기" }))
    // Assert
    await waitFor(() => expect(merge).toHaveBeenCalledWith(P, "tv", BB, SQUID))
  })

  it("T-ui-struct-drag-12 [Validation] the MIME is dedicated: a drag whose payload is not a struct node is ignored", async () => {
    // Arrange
    await setup({ grid: false })
    const [to] = await treeRows("오징어 게임")
    const dt = dtStub()
    dt.setData("application/x-mam-reorder", "1")
    // Act + Assert
    expect(dt.types).not.toContain(STRUCT_NODE_MIME)
    expect(over(to, dt)).toBe(false)
    drop(to, dt)
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument()
  })
})
