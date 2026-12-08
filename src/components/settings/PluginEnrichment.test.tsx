// Categories: Happy (T-ui-enrich-01 extension nested under its base, 01b bundled base first) / Business rule (02 notice when the base is off or absent, 02b merge notice moves into the extension block) / External (06 enrichment_conflict inline message)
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

/** 최상위 카드(목록의 직계 항목) — 중첩 확장 카드는 포함하지 않는다 */
const topCards = async () => {
  const list = await screen.findByRole("list", { name: "설치된 플러그인" })
  return Array.from(list.children).filter((el): el is HTMLElement => el instanceof HTMLElement)
}
const heading = (scope: HTMLElement, name: string) => within(scope).queryByRole("heading", { level: 3, name })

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

describe("settings > plugins — base / extension grouping", () => {
  it("T-ui-enrich-01 [Happy] an extension plugin is nested under the enabled base plugin that builds its target shape, with an 확장 badge and the TMDB section", async () => {
    // Arrange: 확장을 목록 앞에 둬도 기본 카드 아래로 묶인다
    plugins = [tmdbExt(), basePlugin()]
    // Act
    setup()
    const cards = await topCards()
    // Assert: 최상위 카드는 1개(시리즈 정리) — TMDB 는 그 안의 "붙어 있는 확장" 블록
    expect(cards).toHaveLength(1)
    expect(heading(cards[0], "시리즈 정리")).toBeInTheDocument()
    const block = within(cards[0]).getByRole("region", { name: "붙어 있는 확장" })
    const nested = within(block).getByRole("heading", { level: 3, name: "TMDB 메타데이터" }).closest("li") as HTMLElement
    expect(within(nested).getByText("확장")).toBeInTheDocument()
    expect(await within(nested).findByRole("region", { name: "TMDB 메타데이터" })).toBeInTheDocument()
    expect(within(nested).queryByText(NO_TARGET)).not.toBeInTheDocument()
    // 기본 카드 자체는 확장 배지가 없다
    expect(within(cards[0]).getAllByText("확장")).toHaveLength(1)
  })

  it("T-ui-enrich-01b [Business rule] with two enabled bases of the same shape the extension goes under the bundled one", async () => {
    // Arrange: 사용자 설치 구성이 목록 앞
    plugins = [basePlugin({ id: "com.example.my-series", displayName: "내 시리즈", origin: "user", bundledAvailable: false }), tmdbExt(), basePlugin()]
    // Act
    setup()
    const cards = await topCards()
    // Assert
    expect(cards).toHaveLength(2)
    const mine = cards.find((c) => heading(c, "내 시리즈") !== null) as HTMLElement
    const bundled = cards.find((c) => heading(c, "시리즈 정리") !== null) as HTMLElement
    expect(within(mine).queryByRole("region", { name: "붙어 있는 확장" })).not.toBeInTheDocument()
    expect(within(bundled).getByRole("region", { name: "붙어 있는 확장" })).toBeInTheDocument()
  })

  it("T-ui-enrich-02 [Business rule] when the base plugin is off the extension is its own card with the no-target warning, not nested", async () => {
    // Arrange
    plugins = [basePlugin({ enabled: false }), tmdbExt()]
    // Act
    setup()
    const cards = await topCards()
    // Assert
    expect(cards).toHaveLength(2)
    const ext = cards.find((c) => heading(c, "TMDB 메타데이터") !== null) as HTMLElement
    expect(within(ext).getByText(NO_TARGET)).toBeInTheDocument()
    expect(screen.queryByRole("region", { name: "붙어 있는 확장" })).not.toBeInTheDocument()
    // 동의·키 영역은 그대로 쓸 수 있다
    expect(await within(ext).findByRole("region", { name: "TMDB 메타데이터" })).toBeInTheDocument()
  })

  it("T-ui-enrich-02b [Boundary] with no base plugin installed at all the extension card shows the same warning", async () => {
    // Arrange
    plugins = [tmdbExt()]
    // Act
    setup()
    const cards = await topCards()
    // Assert
    expect(cards).toHaveLength(1)
    expect(within(cards[0]).getByText(NO_TARGET)).toBeInTheDocument()
  })

  it("T-ui-enrich-02c [Boundary] a base that is broken (not usable) does not adopt the extension", async () => {
    // Arrange
    plugins = [basePlugin({ status: "broken" }), tmdbExt()]
    // Act
    setup()
    const cards = await topCards()
    // Assert
    expect(cards).toHaveLength(2)
    expect(screen.queryByRole("region", { name: "붙어 있는 확장" })).not.toBeInTheDocument()
  })

  it("T-ui-enrich-02d [Business rule] the merge notice of the base card is shown inside the nested extension block when an extension is nested, and on the base card otherwise", async () => {
    // Arrange: 확장이 묶인 경우
    plugins = [basePlugin({ mergeNotice: { links: 12 } }), tmdbExt()]
    setup()
    const [card] = await topCards()
    const block = within(card).getByRole("region", { name: "붙어 있는 확장" })
    // Assert: 안내는 확장 블록 안에 하나만
    expect(within(block).getByRole("note")).toHaveTextContent("기존 연결 12건이 복원됩니다")
    expect(within(card).getAllByRole("note").filter((n) => /12건/.test(n.textContent ?? ""))).toHaveLength(1)
  })

  it("T-ui-enrich-02e [Boundary] the merge notice stays on the base card when no extension is nested", async () => {
    // Arrange
    plugins = [basePlugin({ mergeNotice: { links: 12 } })]
    // Act
    setup()
    const [card] = await topCards()
    // Assert
    expect(within(card).getByRole("note")).toHaveTextContent("12건")
    expect(within(card).queryByRole("region", { name: "붙어 있는 확장" })).not.toBeInTheDocument()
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
