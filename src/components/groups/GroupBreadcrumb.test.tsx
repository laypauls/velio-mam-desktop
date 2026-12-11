// Categories: Happy (T-ui-libgrp-13 group crumb, group struct crumb, group button returns to the group view)
import { act, screen, waitFor, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { afterEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { MOCK_STRUCT_PLUGIN } from "@/lib/api/mock-struct"
import { useSearchStore } from "@/stores"
import { setupGroups } from "@/test/libraryGroups"

vi.mock("@/lib/ipc-plugin", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/ipc-plugin")>()),
  pluginList: vi.fn(() => Promise.resolve([])),
  onPluginChanged: vi.fn(() => Promise.resolve(() => undefined)),
  onStructChanged: vi.fn(() => Promise.resolve(() => undefined)),
  pluginContributions: vi.fn(() => Promise.resolve({ menuItems: [], exportProviders: [] })),
}))

const P = MOCK_STRUCT_PLUGIN
const fmt = (n: number) => new Intl.NumberFormat("ko-KR").format(n)

afterEach(() => {
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe("group breadcrumb", () => {
  it("T-ui-libgrp-13 [Happy] a group view (series mode) shows 그룹 · 시리즈 수, and a group structure node shows 그룹 › 노드 · 건수 with the group name as a button back to the group", async () => {
    // Arrange
    const { api } = await setupGroups({ groups: [["TV", [2]]] })
    const group = (await api.libraryGroupsList())[0]
    // Act 1: 그룹 보기
    act(() => useSearchStore.getState().setView({ kind: "group", groupId: group.groupId }))
    // Assert 1
    const crumb = await screen.findByRole("navigation", { name: "그룹 경로" })
    expect(within(crumb).getByText("TV")).toHaveAttribute("aria-current", "page")
    const seriesTotal = (await api.structGroupSeries(group.groupId, null, 200)).total
    await waitFor(() => expect(crumb).toHaveTextContent(`· 시리즈 ${fmt(seriesTotal)}개`))
    // Act 2: 그룹 안 구성 노드 (그룹 안에서 건수가 있는 첫 1단 노드)
    const first = (await api.structChildren(P, "tv", null, null, 100, group.groupId)).items[0]
    act(() => useSearchStore.getState().setView({ kind: "structNode", pluginId: P, providerId: "tv", node: first.nodeId, groupId: group.groupId }))
    // Assert 2: 그룹 안 구성이 둘이라(tv·영화) 구성 제목 칸이 따라온다
    await waitFor(() => expect(within(screen.getByRole("navigation", { name: "그룹 경로" })).getByText(first.title)).toHaveAttribute("aria-current", "page"))
    const nav = screen.getByRole("navigation", { name: "그룹 경로" })
    expect(within(nav).getByRole("button", { name: "TV" })).toBeInTheDocument()
    expect(within(nav).getByText("TV 시리즈")).toBeInTheDocument()
    expect(nav).toHaveTextContent(`${fmt(first.count)}개`)
    // Act 3: 그룹 이름 버튼 → 그룹 보기
    await userEvent.setup().click(within(nav).getByRole("button", { name: "TV" }))
    // Assert 3
    expect(useSearchStore.getState().view).toEqual({ kind: "group", groupId: group.groupId })
  })

  it("T-ui-libgrp-13b [Boundary] a global structure node keeps the 구성 경로 breadcrumb without a group crumb", async () => {
    // Arrange
    await setupGroups({ groups: [["TV", [2]]] })
    // Act
    act(() => useSearchStore.getState().setView({ kind: "structNode", pluginId: P, providerId: "tv", node: "unclassified" }))
    // Assert
    const crumb = await screen.findByRole("navigation", { name: "구성 경로" })
    expect(within(crumb).getByText("분류되지 않음")).toHaveAttribute("aria-current", "page")
    expect(screen.queryByRole("navigation", { name: "그룹 경로" })).not.toBeInTheDocument()
  })
  it("T-ui-series-13 [Happy] the group name button of a group structure node returns to the series grid, not the file gallery", async () => {
    // Arrange
    const { api } = await setupGroups({ groups: [["TV", [2]]] })
    const group = (await api.libraryGroupsList())[0]
    const first = (await api.structChildren(P, "tv", null, null, 100, group.groupId)).items[0]
    act(() => useSearchStore.getState().setView({ kind: "structNode", pluginId: P, providerId: "tv", node: first.nodeId, groupId: group.groupId }))
    const nav = await screen.findByRole("navigation", { name: "그룹 경로" })
    // Act
    await userEvent.setup().click(within(nav).getByRole("button", { name: "TV" }))
    // Assert
    expect(await screen.findByRole("listbox", { name: "시리즈 목록" })).toBeInTheDocument()
    expect(screen.queryByRole("listbox", { name: "미디어 목록" })).not.toBeInTheDocument()
    expect(useSearchStore.getState().view).toEqual({ kind: "group", groupId: group.groupId })
  })
})
