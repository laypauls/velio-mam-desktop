// Categories: Happy (T-ui-enrich-01 flat equal cards, 01b bundled base is the target, T-ui-order-01 order sort, 03 order shown) / Business rule (02 no-target warning when the base is off or absent, T-ui-order-02 target line, 02d/02e merge notice stays on the base card) / External (06 enrichment_conflict inline message)
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { render, screen, waitFor, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import i18n from "@/i18n"
import { ApiProvider } from "@/lib/api"
import { createMockApi } from "@/lib/api/mock"
import type { CommandError } from "@/lib/ipc-contract"
import * as ipc from "@/lib/ipc-plugin"
import type { PluginInfo } from "@/lib/ipc-plugin"
import * as tmdb from "@/lib/ipc-tmdb"
import { basePlugin, tmdbPlugin, tmdbStatus } from "@/test/tmdb"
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
  pluginDismissMergeNotice: vi.fn(),
  pluginSettingsStatus: vi.fn(() => Promise.resolve({ declared: false, path: null, exists: false, error: null, unknownKeys: [], invalidKeys: [], secrets: {}, modifiedAt: null, changedSinceLastRun: false })),
  pluginOpenSettings: vi.fn(),
  onPluginChanged: vi.fn(),
}))
vi.mock("@/lib/ipc-tmdb", () => ({
  TMDB_PERMISSION: "meta.tmdb",
  tmdbStatus: vi.fn(),
  tmdbSetConsent: vi.fn(),
  tmdbCheckKey: vi.fn(),
  tmdbClearCache: vi.fn(),
  tmdbRetryFailed: vi.fn(),
  onTmdbChanged: vi.fn(),
}))

let plugins: PluginInfo[] = []

const tmdbExt = (patch: Partial<PluginInfo> = {}) => tmdbPlugin({ origin: "bundled", bundledAvailable: true, enabled: true, ...patch })
const NO_TARGET = "붙일 대상(형태: series)을 만드는 플러그인이 꺼져 있습니다."
const TARGET_LINE = "붙는 대상: 시리즈 정리"

function setup() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  render(
    <QueryClientProvider client={client}>
      <ApiProvider api={createMockApi({ count: 10 })}>
        <PluginsTab />
      </ApiProvider>
    </QueryClientProvider>,
  )
  return { user: userEvent.setup() }
}

/** 목록의 카드(직계 항목)들 — 화면에 보이는 순서 그대로 */
const cards = async () => {
  const list = await screen.findByRole("list", { name: "설치된 플러그인" })
  return Array.from(list.children).filter((el): el is HTMLElement => el instanceof HTMLElement)
}
const heading = (scope: HTMLElement, name: string) => within(scope).queryByRole("heading", { level: 3, name })
const titles = (all: HTMLElement[]) => all.map((c) => within(c).getByRole("heading", { level: 3 }).textContent)
const cardOf = (all: HTMLElement[], name: string) => all.find((c) => heading(c, name) !== null) as HTMLElement

beforeEach(async () => {
  await i18n.changeLanguage("ko")
  plugins = []
  vi.mocked(ipc.pluginList).mockImplementation(() => Promise.resolve(plugins))
  vi.mocked(ipc.pluginTaskCounts).mockResolvedValue([])
  vi.mocked(ipc.pluginListBundled).mockResolvedValue([])
  vi.mocked(ipc.onPluginChanged).mockResolvedValue(() => undefined)
  vi.mocked(tmdb.tmdbStatus).mockResolvedValue(tmdbStatus)
  vi.mocked(tmdb.onTmdbChanged).mockResolvedValue(() => undefined)
})
afterEach(() => vi.clearAllMocks())

describe("settings > plugins — flat equal cards", () => {
  it("T-ui-enrich-01 [Happy] an extension plugin is its own top-level card (not nested) with the TMDB section and its target line", async () => {
    // Arrange: 확장을 목록 앞에 둬도 별도 카드
    plugins = [tmdbExt(), basePlugin()]
    // Act
    setup()
    const all = await cards()
    // Assert
    expect(all).toHaveLength(2)
    const ext = cardOf(all, "TMDB 메타데이터")
    expect(await within(ext).findByRole("region", { name: "TMDB 메타데이터" })).toBeInTheDocument()
    expect(within(ext).getByText(TARGET_LINE)).toBeInTheDocument()
    expect(within(ext).queryByText(NO_TARGET)).not.toBeInTheDocument()
    expect(screen.queryByRole("region", { name: "붙어 있는 확장" })).not.toBeInTheDocument()
  })

  it("T-ui-enrich-01b [Business rule] with two enabled bases of the same shape the target is the bundled one", async () => {
    // Arrange: 사용자 설치 구성이 목록 앞
    plugins = [basePlugin({ id: "com.example.my-series", displayName: "내 시리즈", origin: "user", bundledAvailable: false }), tmdbExt(), basePlugin()]
    // Act
    setup()
    const all = await cards()
    // Assert
    expect(all).toHaveLength(3)
    expect(within(cardOf(all, "TMDB 메타데이터")).getByText(TARGET_LINE)).toBeInTheDocument()
  })

  it("T-ui-enrich-02 [Business rule] when the base plugin is off the extension card shows the no-target warning and no target line", async () => {
    // Arrange
    plugins = [basePlugin({ enabled: false }), tmdbExt()]
    // Act
    setup()
    const all = await cards()
    // Assert
    expect(all).toHaveLength(2)
    const ext = cardOf(all, "TMDB 메타데이터")
    expect(within(ext).getByText(NO_TARGET)).toBeInTheDocument()
    expect(within(ext).queryByText(/붙는 대상/)).not.toBeInTheDocument()
    // 동의·키 영역은 그대로 쓸 수 있다
    expect(await within(ext).findByRole("region", { name: "TMDB 메타데이터" })).toBeInTheDocument()
  })

  it("T-ui-enrich-02b [Boundary] with no base plugin installed at all the extension card shows the same warning", async () => {
    // Arrange
    plugins = [tmdbExt()]
    // Act
    setup()
    const all = await cards()
    // Assert
    expect(all).toHaveLength(1)
    expect(within(all[0]).getByText(NO_TARGET)).toBeInTheDocument()
    expect(within(all[0]).queryByText(/붙는 대상/)).not.toBeInTheDocument()
  })

  it("T-ui-enrich-02c [Boundary] a base that is broken (not usable) is not the target", async () => {
    // Arrange
    plugins = [basePlugin({ status: "broken" }), tmdbExt()]
    // Act
    setup()
    const all = await cards()
    // Assert
    expect(all).toHaveLength(2)
    const ext = cardOf(all, "TMDB 메타데이터")
    expect(within(ext).getByText(NO_TARGET)).toBeInTheDocument()
    expect(within(ext).queryByText(/붙는 대상/)).not.toBeInTheDocument()
  })

  it("T-ui-enrich-02d [Business rule] the merge notice is on the base plugin's own card when an extension plugin exists", async () => {
    // Arrange
    plugins = [basePlugin({ mergeNotice: { links: 12 } }), tmdbExt()]
    // Act
    setup()
    const all = await cards()
    // Assert: 안내는 시리즈 정리 카드에 하나만, TMDB 카드에는 없다
    const base = cardOf(all, "시리즈 정리")
    expect(within(base).getByRole("note")).toHaveTextContent("기존 연결 12건이 복원됩니다")
    expect(within(cardOf(all, "TMDB 메타데이터")).queryByText(/12건/)).not.toBeInTheDocument()
  })

  it("T-ui-enrich-02e [Boundary] the merge notice is on the base card when no extension plugin exists", async () => {
    // Arrange
    plugins = [basePlugin({ mergeNotice: { links: 12 } })]
    // Act
    setup()
    const [card] = await cards()
    // Assert
    expect(within(card).getByRole("note")).toHaveTextContent("12건")
  })

  it("T-ui-order-01 [Happy] cards are flat and ordered by order then id, regardless of the API list order", async () => {
    // Arrange: API 순서(TMDB·사용자·시리즈)가 order 와 다르다. 시리즈·사용자는 같은 order 100 → id 순
    plugins = [
      tmdbExt({ order: 200 }),
      basePlugin({ id: "com.example.my-series", displayName: "내 시리즈", origin: "user", bundledAvailable: false, order: 100 }),
      basePlugin({ order: 100 }),
      basePlugin({ id: "com.example.first", displayName: "맨 앞", origin: "user", bundledAvailable: false, order: 5 }),
    ]
    // Act
    setup()
    const all = await cards()
    // Assert
    expect(titles(all)).toEqual(["맨 앞", "시리즈 정리", "내 시리즈", "TMDB 메타데이터"])
    // 어느 카드 안에도 다른 플러그인 카드(중첩 제목)가 없다
    for (const card of all) expect(within(card).getAllByRole("heading", { level: 3 })).toHaveLength(1)
  })

  it("T-ui-order-02 [Business rule] no 확장 badge; the target line shows with the target on and is replaced by the warning when it is off", async () => {
    // Arrange: 대상 켜짐
    plugins = [basePlugin(), tmdbExt()]
    setup()
    const on = await cards()
    // Assert
    expect(screen.queryByText("확장")).not.toBeInTheDocument()
    expect(within(cardOf(on, "TMDB 메타데이터")).getByText(TARGET_LINE)).toBeInTheDocument()
    expect(within(cardOf(on, "시리즈 정리")).queryByText(/붙는 대상/)).not.toBeInTheDocument()
  })

  it("T-ui-order-02b [Validation] with the target plugin off there is no target line and no 확장 badge, only the warning", async () => {
    // Arrange
    plugins = [basePlugin({ enabled: false }), tmdbExt()]
    // Act
    setup()
    const all = await cards()
    // Assert
    expect(screen.queryByText("확장")).not.toBeInTheDocument()
    expect(screen.queryByText(TARGET_LINE)).not.toBeInTheDocument()
    expect(within(cardOf(all, "TMDB 메타데이터")).getByText(NO_TARGET)).toBeInTheDocument()
  })

  it("T-ui-order-03 [Happy] every card shows its order next to the plugin id", async () => {
    // Arrange
    plugins = [basePlugin({ order: 100 }), tmdbExt({ order: 200 })]
    // Act
    setup()
    const all = await cards()
    // Assert
    expect(within(cardOf(all, "시리즈 정리")).getByText("app.velio.series-mapper · 순서 100")).toBeInTheDocument()
    expect(within(cardOf(all, "TMDB 메타데이터")).getByText("app.velio.tmdb · 순서 200")).toBeInTheDocument()
  })

  it("T-ui-enrich-06 [External] turning on an extension refused with enrichment_conflict shows the localized inline message and keeps it off", async () => {
    // Arrange
    plugins = [basePlugin(), tmdbExt({ enabled: false })]
    const err: CommandError = { code: "enrichment_conflict", message: "conflict" }
    vi.mocked(ipc.pluginSetEnabled).mockRejectedValue(err)
    const { user } = setup()
    const toggle = await screen.findByRole("switch", { name: "TMDB 메타데이터 사용" })
    // Act
    await user.click(toggle)
    // Assert
    const alert = await screen.findByRole("alert")
    expect(alert).toHaveTextContent("같은 대상에 같은 종류의 확장이 이미 켜져 있습니다")
    expect(ipc.pluginSetEnabled).toHaveBeenCalledWith("app.velio.tmdb", true)
    await waitFor(() => expect(screen.getByRole("switch", { name: "TMDB 메타데이터 사용" })).not.toBeChecked())
  })
})
