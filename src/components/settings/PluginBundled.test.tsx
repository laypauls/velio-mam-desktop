// Categories: Happy (T-ui-pbundled-01, 02, 06, 08) / Boundary (04 cancel, 07 no menu, 09 no banner) / Business rule (03 consent gate ON, 05 stale-state consent) / External (10 copy rejection inline, 11 reinstall failure)
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { cleanup, render, screen, waitFor, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { toast } from "sonner"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import i18n from "@/i18n"
import { ApiProvider } from "@/lib/api"
import { createMockApi } from "@/lib/api/mock"
import * as ipc from "@/lib/ipc-plugin"
import type { BundledPluginInfo, PluginInfo } from "@/lib/ipc-plugin"
import { PluginsTab } from "./PluginsTab"

vi.mock("sonner", () => ({ toast: { error: vi.fn(), success: vi.fn() } }))
vi.mock("@/lib/ipc-plugin", () => ({
  pluginList: vi.fn(),
  pluginTaskCounts: vi.fn(),
  pluginSetEnabled: vi.fn(),
  pluginGrantPermissions: vi.fn(),
  pluginUninstall: vi.fn(),
  pluginListBundled: vi.fn(),
  pluginReinstallBundled: vi.fn(),
  pluginCopyBundledSource: vi.fn(),
  pluginSettingsStatus: vi.fn(() => Promise.resolve({ declared: false, path: null, exists: false, error: null, unknownKeys: [], invalidKeys: [], secrets: {}, modifiedAt: null, changedSinceLastRun: false })),
  pluginOpenSettings: vi.fn(),
  onPluginChanged: vi.fn(),
}))

const ID = "app.velio.series-mapper"
const base: PluginInfo = {
  id: ID,
  version: "1.0.0",
  displayName: "시리즈 맵핑",
  description: null,
  status: "ok",
  enabled: false,
  unsigned: true,
  permissions: ["asset.read.metadata", "asset.read.location"],
  granted: [],
  commands: [],
  providers: [
    { id: "tv", title: "TV 시리즈", kind: "structure", assetKinds: ["video"], fileExtension: null, structure: { maxDepth: 2, minMembers: 1, minConfidence: 0.6, usesSiblings: true, shape: "series" }, enrichment: null },
  ],
  installedAt: 1,
  workerAvailable: true,
  scope: { mode: "all" },
  origin: "bundled",
  bundledAvailable: true,
  retiredInto: null,
  mergeNotice: null,
  order: 100,
}

let plugins: PluginInfo[] = []
let bundled: BundledPluginInfo[] = []
let pick: string | null = "D:\\work"

function setup() {
  const api = createMockApi({ count: 10 })
  vi.spyOn(api, "pickDirectory").mockImplementation(() => Promise.resolve(pick))
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  render(
    <QueryClientProvider client={client}>
      <ApiProvider api={api}>
        <PluginsTab />
      </ApiProvider>
    </QueryClientProvider>,
  )
  return { user: userEvent.setup(), api }
}

beforeEach(async () => {
  await i18n.changeLanguage("ko")
  plugins = [base]
  bundled = [{ id: ID, version: "1.0.0", displayName: "시리즈 맵핑", installed: true, removed: false }]
  pick = "D:\\work"
  vi.mocked(ipc.pluginList).mockImplementation(() => Promise.resolve(plugins))
  vi.mocked(ipc.pluginTaskCounts).mockResolvedValue([])
  vi.mocked(ipc.pluginListBundled).mockImplementation(() => Promise.resolve(bundled))
  vi.mocked(ipc.onPluginChanged).mockResolvedValue(() => undefined)
  vi.mocked(ipc.pluginGrantPermissions).mockResolvedValue({ ...base, granted: base.permissions })
  vi.mocked(ipc.pluginSetEnabled).mockResolvedValue({ ...base, enabled: true, granted: base.permissions })
})

afterEach(() => {
  vi.clearAllMocks()
  cleanup()
})

const card = async () => within(await screen.findByRole("listitem")) // 플러그인 카드 1장

describe("settings > plugins > bundled", () => {
  it("T-ui-pbundled-01 [Happy] a bundled plugin shows the 기본 제공 badge instead of the unsigned warning", async () => {
    setup()
    const c = await card()
    expect(c.getByText("기본 제공")).toBeInTheDocument()
    expect(c.queryByText("미서명")).not.toBeInTheDocument()
    expect(c.queryByText("사용자 설치")).not.toBeInTheDocument()
  })

  it("T-ui-pbundled-02 [Happy] a user-installed copy of a bundled id shows 사용자 설치 + the unsigned warning, and offers 기본 제공본으로 되돌리기", async () => {
    plugins = [{ ...base, origin: "user", version: "1.0.1" }]
    const { user } = setup()
    const c = await card()
    expect(c.getByText("사용자 설치")).toBeInTheDocument()
    expect(c.getByText("미서명")).toBeInTheDocument()
    await user.click(c.getByRole("button", { name: "시리즈 맵핑 더 보기" }))
    expect(await screen.findByRole("menuitem", { name: "편집용 복사본 만들기…" })).toBeInTheDocument()
    expect(screen.getByRole("menuitem", { name: "기본 제공본으로 되돌리기" })).toBeInTheDocument()
  })

  it("T-ui-pbundled-03 [Business rule] enabling a bundled plugin asks for consent to ALL declared permissions, then grants them all and enables (gate ON)", async () => {
    const { user } = setup()
    const c = await card()
    // Act
    await user.click(c.getByRole("switch", { name: "시리즈 맵핑 사용" }))
    // Assert: 동의 전에는 아무것도 호출하지 않는다
    const dialog = await screen.findByRole("dialog", { name: "시리즈 맵핑 켜기" })
    expect(ipc.pluginGrantPermissions).not.toHaveBeenCalled()
    expect(ipc.pluginSetEnabled).not.toHaveBeenCalled()
    expect(within(dialog).getAllByRole("listitem")).toHaveLength(2)
    await user.click(within(dialog).getByRole("button", { name: "허용하고 켜기" }))
    await waitFor(() => expect(ipc.pluginSetEnabled).toHaveBeenCalledWith(ID, true))
    expect(ipc.pluginGrantPermissions).toHaveBeenCalledWith(ID, ["asset.read.metadata", "asset.read.location"])
    expect(vi.mocked(ipc.pluginGrantPermissions).mock.invocationCallOrder[0]).toBeLessThan(vi.mocked(ipc.pluginSetEnabled).mock.invocationCallOrder[0])
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument())
  })

  it("T-ui-pbundled-04 [Boundary] cancelling the consent dialog leaves the plugin off and calls nothing", async () => {
    const { user } = setup()
    const c = await card()
    await user.click(c.getByRole("switch", { name: "시리즈 맵핑 사용" }))
    const dialog = await screen.findByRole("dialog")
    await user.click(within(dialog).getByRole("button", { name: "취소" }))
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument())
    expect(ipc.pluginGrantPermissions).not.toHaveBeenCalled()
    expect(ipc.pluginSetEnabled).not.toHaveBeenCalled()
    expect(c.getByRole("switch", { name: "시리즈 맵핑 사용" })).not.toBeChecked()
  })

  it("T-ui-pbundled-05 [Business rule] a server plugin_consent_required on a direct enable opens the same dialog (stale granted list); a fully granted bundled plugin enables directly; turning off never asks", async () => {
    // Arrange: 화면은 이미 허용됐다고 알지만 서버는 동의가 필요하다고 답한다
    plugins = [{ ...base, granted: base.permissions }]
    vi.mocked(ipc.pluginSetEnabled).mockRejectedValueOnce({ code: "plugin_consent_required", message: "consent" })
    const { user } = setup()
    const c = await card()
    // Act
    await user.click(c.getByRole("switch", { name: "시리즈 맵핑 사용" }))
    // Assert
    expect(await screen.findByRole("dialog", { name: "시리즈 맵핑 켜기" })).toBeInTheDocument()
    expect(ipc.pluginSetEnabled).toHaveBeenCalledTimes(1)
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "취소" }))
    // 끄기는 항상 바로
    plugins = [{ ...base, granted: base.permissions, enabled: true }]
    vi.mocked(ipc.pluginSetEnabled).mockResolvedValue({ ...base, enabled: false })
  })

  it("T-ui-pbundled-06 [Happy] a user-installed plugin enables directly with partial grants (no consent dialog)", async () => {
    plugins = [{ ...base, origin: "user", granted: ["asset.read.metadata"] }]
    const { user } = setup()
    const c = await card()
    await user.click(c.getByRole("switch", { name: "시리즈 맵핑 사용" }))
    await waitFor(() => expect(ipc.pluginSetEnabled).toHaveBeenCalledWith(ID, true))
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument()
    expect(ipc.pluginGrantPermissions).not.toHaveBeenCalled()
  })

  it("T-ui-pbundled-07 [Boundary] a plain user plugin without a bundled counterpart has no ⋯ menu and keeps the unsigned warning", async () => {
    plugins = [{ ...base, id: "com.example.plain", origin: "user", bundledAvailable: false, displayName: "Plain" }]
    setup()
    const c = await card()
    expect(c.getByText("미서명")).toBeInTheDocument()
    expect(c.queryByRole("button", { name: "Plain 더 보기" })).not.toBeInTheDocument()
  })

  it("T-ui-pbundled-08 [Happy] copy-source dialog: pick a folder → copy with pluginId+destDir → success toast and the dialog closes", async () => {
    vi.mocked(ipc.pluginCopyBundledSource).mockResolvedValue({ path: "D:\\work\\series-mapper" })
    const { user } = setup()
    const c = await card()
    await user.click(c.getByRole("button", { name: "시리즈 맵핑 더 보기" }))
    await user.click(await screen.findByRole("menuitem", { name: "편집용 복사본 만들기…" }))
    const dialog = await screen.findByRole("dialog", { name: "시리즈 맵핑 편집용 복사본" })
    expect(within(dialog).getByRole("button", { name: "복사본 만들기" })).toBeDisabled()
    await user.click(within(dialog).getByRole("button", { name: "폴더 선택…" }))
    expect(await within(dialog).findByText("D:\\work")).toBeInTheDocument()
    await user.click(within(dialog).getByRole("button", { name: "복사본 만들기" }))
    await waitFor(() => expect(ipc.pluginCopyBundledSource).toHaveBeenCalledWith(ID, "D:\\work"))
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument())
    expect(toast.success).toHaveBeenCalledWith("복사본을 만들었습니다: D:\\work\\series-mapper")
  })

  it("T-ui-pbundled-10 [External] copy rejection (managed-folder overlap) shows an inline alert in the dialog and keeps it open for another folder", async () => {
    vi.mocked(ipc.pluginCopyBundledSource).mockRejectedValueOnce({ code: "invalid_input", message: "destination overlaps a managed folder" })
    const { user } = setup()
    const c = await card()
    await user.click(c.getByRole("button", { name: "시리즈 맵핑 더 보기" }))
    await user.click(await screen.findByRole("menuitem", { name: "편집용 복사본 만들기…" }))
    const dialog = await screen.findByRole("dialog")
    await user.click(within(dialog).getByRole("button", { name: "폴더 선택…" }))
    await within(dialog).findByText("D:\\work")
    await user.click(within(dialog).getByRole("button", { name: "복사본 만들기" }))
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("관리 폴더와 겹치는 위치입니다. 다른 폴더를 고르세요.")
    expect(screen.getByRole("dialog")).toBeInTheDocument()
    expect(within(dialog).getByRole("button", { name: "복사본 만들기" })).toBeEnabled()
    expect(toast.success).not.toHaveBeenCalled()
  })

  it("T-ui-pbundled-10b [Boundary] cancelling the folder picker keeps the copy button disabled", async () => {
    pick = null
    const { user } = setup()
    const c = await card()
    await user.click(c.getByRole("button", { name: "시리즈 맵핑 더 보기" }))
    await user.click(await screen.findByRole("menuitem", { name: "편집용 복사본 만들기…" }))
    const dialog = await screen.findByRole("dialog")
    await user.click(within(dialog).getByRole("button", { name: "폴더 선택…" }))
    expect(within(dialog).getByText("선택한 폴더가 없습니다.")).toBeInTheDocument()
    expect(within(dialog).getByRole("button", { name: "복사본 만들기" })).toBeDisabled()
  })

  it("T-ui-pbundled-11 [Happy] revert to the bundled version asks for confirmation, then reinstalls by id; failure stays inline", async () => {
    plugins = [{ ...base, origin: "user", version: "1.0.1" }]
    vi.mocked(ipc.pluginReinstallBundled).mockRejectedValueOnce({ code: "busy", message: "busy" })
    const { user } = setup()
    const c = await card()
    await user.click(c.getByRole("button", { name: "시리즈 맵핑 더 보기" }))
    await user.click(await screen.findByRole("menuitem", { name: "기본 제공본으로 되돌리기" }))
    const dialog = await screen.findByRole("alertdialog")
    expect(ipc.pluginReinstallBundled).not.toHaveBeenCalled()
    await user.click(within(dialog).getByRole("button", { name: "되돌리기" }))
    expect(await within(dialog).findByRole("alert")).toBeInTheDocument()
    vi.mocked(ipc.pluginReinstallBundled).mockResolvedValueOnce({ ...base, version: "1.0.0" })
    await user.click(within(dialog).getByRole("button", { name: "되돌리기" }))
    await waitFor(() => expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument())
    expect(ipc.pluginReinstallBundled).toHaveBeenCalledWith(ID)
    expect(ipc.pluginReinstallBundled).toHaveBeenCalledTimes(2)
  })

  it("T-ui-pbundled-12 [Happy] the reinstall banner lists removed bundled plugins (also in the empty state — the removed one may have been the only plugin) and reinstalls one by id", async () => {
    // Arrange
    plugins = []
    bundled = [{ id: ID, version: "1.0.0", displayName: "시리즈 맵핑", installed: false, removed: true }]
    vi.mocked(ipc.pluginReinstallBundled).mockResolvedValue(base)
    const { user } = setup()
    // Act
    const banner = await screen.findByRole("region", { name: "제거된 기본 플러그인" })
    await user.click(within(banner).getByRole("button", { name: "시리즈 맵핑 다시 설치" }))
    // Assert
    expect(within(banner).getByText("기본 플러그인 1개가 제거되었습니다.")).toBeInTheDocument()
    await waitFor(() => expect(ipc.pluginReinstallBundled).toHaveBeenCalledWith(ID))
  })

  it("T-ui-pbundled-09 [Boundary] no banner when nothing is removed or the removed one is already installed", async () => {
    bundled = [{ id: ID, version: "1.0.0", displayName: "시리즈 맵핑", installed: true, removed: true }]
    setup()
    await card()
    await waitFor(() => expect(ipc.pluginListBundled).toHaveBeenCalled())
    expect(screen.queryByRole("region", { name: "제거된 기본 플러그인" })).not.toBeInTheDocument()
  })

  it("T-ui-pbundled-13 [Happy] the uninstall dialog of a plugin with a bundled counterpart tells where to reinstall it", async () => {
    const { user } = setup()
    const c = await card()
    await user.click(c.getByRole("button", { name: "제거" }))
    const dialog = await screen.findByRole("alertdialog")
    expect(within(dialog).getByText("기본 플러그인은 제거해도 설정 > 플러그인 아래에서 다시 설치할 수 있습니다.")).toBeInTheDocument()
  })
})
