// Categories: Happy (T-ui-pmerge-01 badge, 04 notice, 05 dismiss) / Boundary (03 user copy unaffected, 06 notice absent) / Business rule (02 retired toggle off, 07 enabled retired can be turned off) / External (08 dismiss failure inline)
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { cleanup, render, screen, waitFor, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import i18n from "@/i18n"
import { ApiProvider } from "@/lib/api"
import { createMockApi } from "@/lib/api/mock"
import * as ipc from "@/lib/ipc-plugin"
import type { PluginInfo } from "@/lib/ipc-plugin"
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
  pluginDismissMergeNotice: vi.fn(),
  pluginSettingsStatus: vi.fn(() => Promise.resolve({ declared: false, path: null, exists: false, error: null, unknownKeys: [], invalidKeys: [], secrets: {}, modifiedAt: null, changedSinceLastRun: false })),
  pluginOpenSettings: vi.fn(),
  onPluginChanged: vi.fn(),
}))

const SERIES = "app.velio.series-mapper"
const TMDB = "app.velio.tmdb-mapper"
const series: PluginInfo = {
  id: SERIES,
  version: "3.0.0",
  displayName: "시리즈 정리",
  description: null,
  status: "ok",
  enabled: true,
  unsigned: true,
  permissions: ["asset.read.metadata"],
  granted: ["asset.read.metadata"],
  commands: [],
  providers: [],
  installedAt: 1,
  workerAvailable: true,
  scope: { mode: "all" },
  origin: "bundled",
  bundledAvailable: true,
  retiredInto: null,
  mergeNotice: null,
  order: 100,
}
const retired: PluginInfo = { ...series, id: TMDB, version: "1.0.2", displayName: "TMDB 메타데이터", enabled: false, granted: [], retiredInto: SERIES }

let plugins: PluginInfo[] = []

function setup() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  render(
    <QueryClientProvider client={client}>
      <ApiProvider api={createMockApi({ count: 10 })}>
        <PluginsTab />
      </ApiProvider>
    </QueryClientProvider>,
  )
  return userEvent.setup()
}

beforeEach(async () => {
  await i18n.changeLanguage("ko")
  plugins = [series, retired]
  vi.mocked(ipc.pluginList).mockImplementation(() => Promise.resolve(plugins))
  vi.mocked(ipc.pluginTaskCounts).mockResolvedValue([])
  vi.mocked(ipc.pluginListBundled).mockResolvedValue([])
  vi.mocked(ipc.onPluginChanged).mockResolvedValue(() => undefined)
})

afterEach(() => {
  vi.clearAllMocks()
  cleanup()
})

/** 표시 이름으로 카드 한 장을 찾는다 */
const card = async (name: string) => {
  const items = await screen.findAllByRole("listitem")
  const found = items.find((li) => within(li).queryByRole("heading", { name }) !== null)
  if (!found) throw new Error(`card not found: ${name}`)
  return within(found)
}

describe("settings > plugins > merge", () => {
  it("T-ui-pmerge-01 [Happy] a retired bundled plugin shows the merged badge with the target's display name and keeps 제거", async () => {
    setup()
    const c = await card("TMDB 메타데이터")
    expect(c.getByText("시리즈 정리에 통합됨")).toBeInTheDocument()
    expect(c.getByRole("button", { name: "제거" })).toBeInTheDocument()
    const other = await card("시리즈 정리")
    expect(other.queryByText(/통합됨/)).not.toBeInTheDocument()
  })

  it("T-ui-pmerge-01b [Boundary] when the target is not in the list the badge falls back to the id", async () => {
    plugins = [retired]
    setup()
    const c = await card("TMDB 메타데이터")
    expect(c.getByText(`${SERIES}에 통합됨`)).toBeInTheDocument()
  })

  it("T-ui-pmerge-02 [Business rule] a retired plugin that is off cannot be turned on and explains why", async () => {
    setup()
    const c = await card("TMDB 메타데이터")
    expect(c.getByRole("switch", { name: "TMDB 메타데이터 사용" })).toBeDisabled()
    expect(c.getByText(/다시 켤 수 없습니다/)).toBeInTheDocument()
  })

  it("T-ui-pmerge-07 [Business rule] a retired plugin that is still on can be turned off", async () => {
    plugins = [series, { ...retired, enabled: true }]
    setup()
    const c = await card("TMDB 메타데이터")
    expect(c.getByRole("switch", { name: "TMDB 메타데이터 사용" })).toBeEnabled()
  })

  it("T-ui-pmerge-03 [Boundary] a user-installed copy (retiredInto null) is unaffected: no badge, toggle usable", async () => {
    plugins = [{ ...retired, origin: "user", retiredInto: null }]
    setup()
    const c = await card("TMDB 메타데이터")
    expect(c.queryByText(/통합됨/)).not.toBeInTheDocument()
    expect(c.queryByText(/다시 켤 수 없습니다/)).not.toBeInTheDocument()
    expect(c.getByRole("switch", { name: "TMDB 메타데이터 사용" })).toBeEnabled()
  })

  it("T-ui-pmerge-04 [Happy] the series card shows the one-time notice with the link count", async () => {
    plugins = [{ ...series, mergeNotice: { links: 37 } }, retired]
    setup()
    const c = await card("시리즈 정리")
    expect(c.getByRole("note")).toHaveTextContent("TMDB 연결이 이 플러그인으로 통합되었습니다. TMDB 에 동의하면 기존 연결 37건이 복원됩니다.")
    // 안내는 통합 대상 카드에만
    const other = await card("TMDB 메타데이터")
    expect(other.queryByRole("note")).not.toBeInTheDocument()
  })

  it("T-ui-pmerge-05 [Happy] closing the notice calls pluginDismissMergeNotice and hides it after the list reloads", async () => {
    plugins = [{ ...series, mergeNotice: { links: 5 } }]
    vi.mocked(ipc.pluginDismissMergeNotice).mockImplementation(() => {
      plugins = [series]
      return Promise.resolve(series)
    })
    const user = setup()
    const c = await card("시리즈 정리")
    await user.click(c.getByRole("button", { name: "안내 닫기" }))
    await waitFor(() => expect(ipc.pluginDismissMergeNotice).toHaveBeenCalledWith(SERIES))
    await waitFor(() => expect(screen.queryByRole("note")).not.toBeInTheDocument())
  })

  it("T-ui-pmerge-06 [Boundary] no notice when mergeNotice is null", async () => {
    setup()
    await card("시리즈 정리")
    expect(screen.queryByRole("note")).not.toBeInTheDocument()
  })

  it("T-ui-pmerge-08 [External] a failed dismissal shows an inline alert and keeps the notice", async () => {
    plugins = [{ ...series, mergeNotice: { links: 5 } }]
    vi.mocked(ipc.pluginDismissMergeNotice).mockRejectedValue({ code: "not_found", message: "x" })
    const user = setup()
    const c = await card("시리즈 정리")
    await user.click(c.getByRole("button", { name: "안내 닫기" }))
    const note = within(await screen.findByRole("note"))
    expect(await note.findByRole("alert")).toBeInTheDocument()
    expect(note.getByRole("button", { name: "안내 닫기" })).toBeEnabled()
  })
})
