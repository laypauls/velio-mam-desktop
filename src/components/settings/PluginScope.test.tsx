// Categories: Happy (T-ui-pscope-01~03, 05, 07) / Boundary (04, 06) / Business rule (08, 09) / External (10)
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { render, screen, waitFor, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import { ApiProvider } from "@/lib/api"
import { createMockApi } from "@/lib/api/mock"
import type { ManagedFolder } from "@/lib/ipc"
import * as ipc from "@/lib/ipc-plugin"
import type { PluginInfo, PluginScope } from "@/lib/ipc-plugin"
import fixtureJson from "../../../src-tauri/src/plugin_ipc_fixture.json"
import { PluginsTab } from "./PluginsTab"

vi.mock("sonner", () => ({ toast: { error: vi.fn(), success: vi.fn() } }))
vi.mock("@/lib/ipc-plugin", () => ({
  pluginList: vi.fn(),
  pluginTaskCounts: vi.fn(),
  pluginSetScope: vi.fn(),
  pluginRunAll: vi.fn(),
  pluginSettingsStatus: vi.fn(() => Promise.resolve({ declared: false, path: null, exists: false, error: null, unknownKeys: [], invalidKeys: [], secrets: {}, modifiedAt: null, changedSinceLastRun: false })),
  pluginOpenSettings: vi.fn(),
  onPluginChanged: vi.fn(),
}))

const fixture = fixtureJson as unknown as { pluginInfo: PluginInfo }
// 공유 픽스처의 pluginInfo 는 기본 제공(bundled)·구성 provider 를 포함한다 — 이 파일은 구성 provider 가 없는 사용자 설치본의 동작(전체 실행 한 개 라벨 등)을 시험한다
const base: PluginInfo = { ...fixture.pluginInfo, origin: "user", bundledAvailable: false, providers: fixture.pluginInfo.providers.filter((p) => p.kind !== "structure"), scope: { mode: "all" } }
const withScope = (scope: PluginScope, extra: Partial<PluginInfo> = {}): PluginInfo => ({ ...base, scope, ...extra })

let plugins: PluginInfo[] = []
let folders: ManagedFolder[] = []

async function setup(empty = false) {
  const api = createMockApi({ count: 10 })
  const [first] = await api.listFolders()
  folders = [
    { ...first, folderId: 1, path: "D:\\Photos", alias: null, hidden: false },
    { ...first, folderId: 2, path: "\\\\nas\\share\\photo", alias: "사진(NAS)", hidden: false },
    { ...first, folderId: 3, path: "E:\\Archive", alias: null, hidden: true },
  ]
  if (empty) folders = []
  vi.spyOn(api, "listFolders").mockImplementation(() => Promise.resolve(folders))
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  render(
    <QueryClientProvider client={client}>
      <ApiProvider api={api}>
        <PluginsTab />
      </ApiProvider>
    </QueryClientProvider>
  )
  return userEvent.setup()
}

beforeEach(() => {
  Element.prototype.hasPointerCapture ??= () => false
  Element.prototype.scrollIntoView ??= () => undefined
  plugins = []
  vi.mocked(ipc.pluginList).mockImplementation(() => Promise.resolve(plugins))
  vi.mocked(ipc.pluginTaskCounts).mockImplementation(() => Promise.resolve([]))
  vi.mocked(ipc.onPluginChanged).mockImplementation(() => Promise.resolve(() => undefined))
  vi.mocked(ipc.pluginSetScope).mockImplementation((id, scope) => {
    plugins = plugins.map((p) => (p.id === id ? { ...p, scope } : p))
    return Promise.resolve(plugins[0])
  })
})

afterEach(() => vi.clearAllMocks())

const scopeSelect = () => screen.findByRole("combobox", { name: "적용 범위" })

describe("settings > plugins > scope", () => {
  it("T-ui-pscope-01 [Happy] all mode shows the scope select, no folder button/summary, and the plain run-all label", async () => {
    plugins = [base]
    await setup()
    expect(await scopeSelect()).toHaveTextContent("콘텐츠 전체")
    expect(screen.queryByRole("button", { name: "폴더 선택…" })).not.toBeInTheDocument()
    expect(screen.getByRole("button", { name: "전체 실행" })).toBeInTheDocument()
    expect(screen.queryByRole("button", { name: "범위 내 전체 실행" })).not.toBeInTheDocument()
  })

  it("T-ui-pscope-02 [Happy] folders mode shows the pick button, the selected folder names with count, and the scoped run-all label", async () => {
    plugins = [withScope({ mode: "folders", folderIds: [1, 2] })]
    await setup()
    expect(await scopeSelect()).toHaveTextContent("선택한 관리 폴더")
    expect(screen.getByRole("button", { name: "폴더 선택…" })).toBeEnabled()
    expect(await screen.findByText("D:\\Photos, 사진(NAS) · 2개 폴더")).toBeInTheDocument()
    expect(screen.getByRole("button", { name: "범위 내 전체 실행" })).toBeInTheDocument()
    expect(screen.queryByRole("button", { name: "전체 실행" })).not.toBeInTheDocument()
  })

  it("T-ui-pscope-03 [Happy] switching folders → all saves immediately and shows the expansion hint once", async () => {
    plugins = [withScope({ mode: "folders", folderIds: [1] })]
    const user = await setup()
    await user.click(await scopeSelect())
    await user.click(await screen.findByRole("option", { name: "콘텐츠 전체" }))
    await waitFor(() => expect(ipc.pluginSetScope).toHaveBeenCalledWith(base.id, { mode: "all" }))
    expect(await screen.findByRole("status")).toHaveTextContent("이제 모든 폴더가 포함됩니다. 기존 파일은 '전체 실행'을 눌러야 처리됩니다.")
    expect(await screen.findByRole("button", { name: "전체 실행" })).toBeInTheDocument() // 힌트가 가리키는 버튼 문구와 같다
    await waitFor(() => expect(screen.getByRole("combobox", { name: "적용 범위" })).toHaveTextContent("콘텐츠 전체"))
  })

  it("T-ui-pscope-04 [Boundary] choosing folders from all opens the dialog; cancelling keeps all and never saves", async () => {
    plugins = [base]
    const user = await setup()
    await user.click(await scopeSelect())
    await user.click(await screen.findByRole("option", { name: "선택한 관리 폴더" }))
    const dialog = await screen.findByRole("dialog", { name: "적용할 관리 폴더" })
    expect(within(dialog).getByText("선택한 폴더 안의 파일에만 자동으로 실행됩니다.")).toBeInTheDocument()
    await user.click(within(dialog).getByRole("button", { name: "취소" }))
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument())
    expect(ipc.pluginSetScope).not.toHaveBeenCalled()
    expect(screen.getByRole("combobox", { name: "적용 범위" })).toHaveTextContent("콘텐츠 전체")
  })

  it("T-ui-pscope-05 [Happy] dialog lists folders with a hidden badge; saving sends the checked ids and shows the hint", async () => {
    plugins = [base]
    const user = await setup()
    await user.click(await scopeSelect())
    await user.click(await screen.findByRole("option", { name: "선택한 관리 폴더" }))
    const dialog = await screen.findByRole("dialog")
    expect(within(dialog).getAllByRole("checkbox")).toHaveLength(3)
    expect(within(dialog).getByText("사진(NAS)")).toBeInTheDocument()
    expect(within(dialog).getAllByText("숨김")).toHaveLength(1)
    expect(within(dialog).getByText("새로 포함된 폴더의 기존 파일은 '범위 내 전체 실행'을 눌러야 처리됩니다.")).toBeInTheDocument()
    await user.click(within(dialog).getByRole("checkbox", { name: /D:\\Photos/ }))
    await user.click(within(dialog).getByRole("checkbox", { name: /E:\\Archive/ }))
    await user.click(within(dialog).getByRole("button", { name: "저장" }))
    await waitFor(() => expect(ipc.pluginSetScope).toHaveBeenCalledWith(base.id, { mode: "folders", folderIds: [1, 3] }))
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument())
    expect(await screen.findByRole("status")).toHaveTextContent("'범위 내 전체 실행'")
    expect(await screen.findByRole("button", { name: "범위 내 전체 실행" })).toBeInTheDocument()
  })

  it("T-ui-pscope-06 [Boundary] save is disabled with 0 selected and enabled again after checking one", async () => {
    plugins = [base]
    const user = await setup()
    await user.click(await scopeSelect())
    await user.click(await screen.findByRole("option", { name: "선택한 관리 폴더" }))
    const dialog = await screen.findByRole("dialog")
    expect(within(dialog).getByRole("button", { name: "저장" })).toBeDisabled()
    await user.click(within(dialog).getAllByRole("checkbox")[1])
    expect(within(dialog).getByRole("button", { name: "저장" })).toBeEnabled()
    await user.click(within(dialog).getAllByRole("checkbox")[1])
    expect(within(dialog).getByRole("button", { name: "저장" })).toBeDisabled()
  })

  it("T-ui-pscope-07 [Boundary] no managed folders → empty state in the dialog and save stays disabled", async () => {
    plugins = [base]
    const user = await setup(true)
    await user.click(await scopeSelect())
    await user.click(await screen.findByRole("option", { name: "선택한 관리 폴더" }))
    const dialog = await screen.findByRole("dialog")
    await waitFor(() => expect(within(dialog).getByRole("heading", { name: "관리 폴더가 없습니다" })).toBeInTheDocument())
    expect(within(dialog).getByRole("button", { name: "저장" })).toBeDisabled()
  })

  it("T-ui-pscope-08 [Business rule] folders mode with an empty list warns that automatic processing stopped and offers the picker", async () => {
    plugins = [withScope({ mode: "folders", folderIds: [] })]
    const user = await setup()
    const alert = await screen.findByRole("alert")
    expect(alert).toHaveTextContent("선택한 폴더가 없어 자동 처리가 멈췄습니다.")
    await user.click(within(alert).getByRole("button", { name: "폴더 선택…" }))
    expect(await screen.findByRole("dialog", { name: "적용할 관리 폴더" })).toBeInTheDocument()
  })

  it("T-ui-pscope-09 [Business rule] the named run-all variant is scoped too when a plugin has several providers", async () => {
    const [p0] = base.providers
    plugins = [withScope({ mode: "folders", folderIds: [1] }, { providers: [p0, { ...p0, id: "second", title: "Second", kind: "analysis" }] })]
    await setup()
    expect(await screen.findByRole("button", { name: `${p0.title} 범위 내 전체 실행` })).toBeInTheDocument()
    expect(screen.getByRole("button", { name: "Second 범위 내 전체 실행" })).toBeInTheDocument()
  })

  it("T-ui-pscope-10 [External] a rejected save renders an inline alert in the card and keeps the previous scope", async () => {
    plugins = [base]
    vi.mocked(ipc.pluginSetScope).mockRejectedValue({ code: "invalid_input", message: "x" })
    const user = await setup()
    await user.click(await scopeSelect())
    await user.click(await screen.findByRole("option", { name: "선택한 관리 폴더" }))
    const dialog = await screen.findByRole("dialog")
    await user.click(within(dialog).getAllByRole("checkbox")[0])
    await user.click(within(dialog).getByRole("button", { name: "저장" }))
    expect(await screen.findByRole("alert")).toHaveTextContent("입력값이 올바르지 않습니다.")
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument())
    expect(screen.getByRole("combobox", { name: "적용 범위" })).toHaveTextContent("콘텐츠 전체")
  })
})

describe("settings > plugins > scope (summary count)", () => {
  it("T-ui-pscope-11 [Boundary] a single selected folder uses the singular count text", async () => {
    plugins = [withScope({ mode: "folders", folderIds: [2] })]
    await setup()
    expect(await screen.findByText("사진(NAS) · 1개 폴더")).toBeInTheDocument()
  })
})
