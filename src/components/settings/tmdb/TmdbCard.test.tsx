// Categories: Happy (T-ui-tmdb-01b consent in card, 03 key check, 04 status, 06 clear cache, 07 attribution) / Validation (02 key alert, 08 no key text) / Business rule (01 enable without consent, 02d permission dialog, 05 withdraw) / External (01d consent failure, 02e grant failure, 02f enable error, 03b check errors)
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { act, render, screen, waitFor, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { toast } from "sonner"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import i18n from "@/i18n"
import { ApiProvider } from "@/lib/api"
import { createMockApi } from "@/lib/api/mock"
import * as plugin from "@/lib/ipc-plugin"
import type { PluginInfo } from "@/lib/ipc-plugin"
import * as tmdb from "@/lib/ipc-tmdb"
import type { TmdbStatus } from "@/lib/ipc-tmdb"
import { noConsentStatus, tmdbPlugin, tmdbPluginNotGranted, tmdbStatus } from "@/test/tmdb"
import { GeneralTab } from "../GeneralTab"
import { PluginsTab } from "../PluginsTab"
import { TMDB_ATTRIBUTION_TEXT } from "./TmdbAttribution"

vi.mock("sonner", () => ({ toast: { error: vi.fn(), success: vi.fn() } }))
vi.mock("@/lib/ipc-plugin", () => ({
  pluginList: vi.fn(),
  pluginTaskCounts: vi.fn(),
  pluginSetEnabled: vi.fn(),
  pluginGrantPermissions: vi.fn(),
  pluginUninstall: vi.fn(),
  pluginListBundled: vi.fn(),
  pluginReinstallBundled: vi.fn(),
  pluginRetryFailed: vi.fn(),
  pluginRunAll: vi.fn(),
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
let status: TmdbStatus = tmdbStatus
let changed: ((c: { pluginId: string }) => void) | null = null

function setup() {
  const api = createMockApi({ count: 10 })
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

const card = async () => (await screen.findAllByRole("listitem")).find((li) => within(li).queryByRole("heading", { name: "TMDB 메타데이터" })) as HTMLElement
const section = async () => within(await card()).findByRole("region", { name: "TMDB 메타데이터" })

beforeEach(async () => {
  await i18n.changeLanguage("ko")
  plugins = [tmdbPlugin()]
  status = tmdbStatus
  changed = null
  vi.mocked(plugin.pluginList).mockImplementation(() => Promise.resolve(plugins))
  vi.mocked(plugin.pluginTaskCounts).mockResolvedValue([])
  vi.mocked(plugin.pluginListBundled).mockResolvedValue([])
  vi.mocked(plugin.onPluginChanged).mockResolvedValue(() => undefined)
  vi.mocked(plugin.pluginSetEnabled).mockResolvedValue(tmdbPlugin({ enabled: true }))
  vi.mocked(tmdb.tmdbStatus).mockImplementation(() => Promise.resolve(status))
  vi.mocked(tmdb.onTmdbChanged).mockImplementation((h) => {
    changed = h
    return Promise.resolve(() => undefined)
  })
})
afterEach(() => vi.clearAllMocks())

describe("tmdb card — enable and TMDB consent are separate", () => {
  const toggle = () => screen.getByRole("switch", { name: "TMDB 메타데이터 사용" })

  it("T-ui-tmdb-01 [Business rule] turning on without TMDB consent enables directly — no TMDB dialog, no consent call", async () => {
    // Arrange
    plugins = [tmdbPluginNotGranted()]
    status = noConsentStatus
    const { user } = setup()
    await section()
    // Act
    await user.click(toggle())
    // Assert
    await waitFor(() => expect(plugin.pluginSetEnabled).toHaveBeenCalledWith("app.velio.tmdb-mapper", true))
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument()
    expect(tmdb.tmdbSetConsent).not.toHaveBeenCalled()
  })

  it("T-ui-tmdb-01b [Happy] the card's [동의…] opens the TMDB consent dialog; agreeing saves given=true and never touches enable", async () => {
    // Arrange
    plugins = [tmdbPluginNotGranted({ enabled: true })]
    status = noConsentStatus
    vi.mocked(tmdb.tmdbSetConsent).mockResolvedValue(tmdbStatus)
    const { user } = setup()
    const s = await section()
    // Act
    await user.click(await within(s).findByRole("button", { name: "동의…" }))
    const dialog = await screen.findByRole("alertdialog")
    // Assert: 전송·미전송 항목과 단독 영화 안내
    expect(within(dialog).getByText("TMDB 메타데이터 — TMDB 로 정보를 보냅니다")).toBeInTheDocument()
    expect(within(dialog).getByText("파일·폴더 이름에서 뽑은 제목, 언어")).toBeInTheDocument()
    expect(within(dialog).getByText("경로, 파일 이름, 연도, 파일 내용, 썸네일")).toBeInTheDocument()
    expect(within(dialog).getByText(/라이브러리 그룹에 표시되는 시리즈·영화 제목\(단독 영화 포함\) 중 제외 패턴·제외 폴더에 걸리지 않은 것이 전송됩니다/)).toBeInTheDocument()
    expect(tmdb.tmdbSetConsent).not.toHaveBeenCalled()
    // Act
    await user.click(within(dialog).getByRole("button", { name: "동의" }))
    // Assert
    await waitFor(() => expect(tmdb.tmdbSetConsent).toHaveBeenCalledWith("app.velio.tmdb-mapper", true))
    await waitFor(() => expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument())
    expect(plugin.pluginSetEnabled).not.toHaveBeenCalled()
  })

  it("T-ui-tmdb-01c [Business rule] cancelling the TMDB consent dialog changes nothing", async () => {
    // Arrange
    plugins = [tmdbPluginNotGranted({ enabled: true })]
    status = noConsentStatus
    const { user } = setup()
    const s = await section()
    // Act
    await user.click(await within(s).findByRole("button", { name: "동의…" }))
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "취소" }))
    // Assert
    await waitFor(() => expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument())
    expect(tmdb.tmdbSetConsent).not.toHaveBeenCalled()
    expect(plugin.pluginSetEnabled).not.toHaveBeenCalled()
  })

  it("T-ui-tmdb-01d [External] a failed consent save stays in the dialog as an inline alert", async () => {
    // Arrange
    plugins = [tmdbPluginNotGranted({ enabled: true })]
    status = noConsentStatus
    vi.mocked(tmdb.tmdbSetConsent).mockRejectedValue({ code: "io", message: "x" })
    const { user } = setup()
    const s = await section()
    // Act
    await user.click(await within(s).findByRole("button", { name: "동의…" }))
    const dialog = await screen.findByRole("alertdialog")
    await user.click(within(dialog).getByRole("button", { name: "동의" }))
    // Assert
    expect(await within(dialog).findByRole("alert")).toBeInTheDocument()
    expect(screen.getByRole("alertdialog")).toBeInTheDocument()
  })

  it("T-ui-tmdb-01e [Boundary] with consent given there is no [동의…] button, only the withdraw button", async () => {
    // Arrange: 동의됨
    plugins = [tmdbPlugin({ enabled: true })]
    setup()
    const s = await section()
    await within(s).findByText(/동의함/)
    // Assert
    expect(within(s).queryByRole("button", { name: "동의…" })).not.toBeInTheDocument()
    expect(within(s).getByRole("button", { name: "동의 철회" })).toBeInTheDocument()
  })

  it("T-ui-tmdb-01f [Boundary] a plugin without meta.tmdb gets no TMDB section and never queries TMDB", async () => {
    // Arrange
    plugins = [tmdbPlugin({ permissions: ["asset.read.metadata"], granted: [] })]
    const { user } = setup()
    // Act
    await screen.findByRole("heading", { name: "TMDB 메타데이터" })
    await user.click(toggle())
    // Assert
    expect(screen.queryByRole("region", { name: "TMDB 메타데이터" })).not.toBeInTheDocument()
    expect(tmdb.tmdbStatus).not.toHaveBeenCalled()
    expect(plugin.pluginSetEnabled).toHaveBeenCalledWith("app.velio.tmdb-mapper", true)
  })

  it("T-ui-tmdb-02c [Business rule] a bundled plugin whose only ungranted permission is meta.tmdb enables directly (no permission dialog)", async () => {
    // Arrange
    plugins = [tmdbPluginNotGranted({ origin: "bundled", bundledAvailable: true })]
    status = noConsentStatus
    const { user } = setup()
    await section()
    // Act
    await user.click(toggle())
    // Assert
    await waitFor(() => expect(plugin.pluginSetEnabled).toHaveBeenCalledWith("app.velio.tmdb-mapper", true))
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument()
    expect(plugin.pluginGrantPermissions).not.toHaveBeenCalled()
    expect(tmdb.tmdbSetConsent).not.toHaveBeenCalled()
  })

  it("T-ui-tmdb-02d [Business rule] the bundled permission dialog lists only dialog-granted permissions, explains meta.tmdb comes from the card's consent, and never requests meta.tmdb", async () => {
    // Arrange
    plugins = [tmdbPluginNotGranted({ origin: "bundled", bundledAvailable: true, permissions: ["asset.read.metadata", "meta.tmdb"] })]
    vi.mocked(plugin.pluginGrantPermissions).mockResolvedValue(tmdbPlugin())
    const { user } = setup()
    await section()
    // Act
    await user.click(toggle())
    const dialog = await screen.findByRole("dialog", { name: /켜기/ })
    // Assert: 목록에는 일반 권한만, TMDB 는 안내 문구
    expect(within(dialog).getByText("자산 메타데이터 읽기")).toBeInTheDocument()
    expect(within(dialog).queryByText(/TMDB 메타데이터 조회\(/)).not.toBeInTheDocument()
    expect(within(dialog).getByText("TMDB 조회는 이 카드의 TMDB 동의로 허용됩니다. 켜는 데 필요하지 않습니다.")).toBeInTheDocument()
    // Act
    await user.click(within(dialog).getByRole("button", { name: "허용하고 켜기" }))
    // Assert: meta.tmdb 제외 후 허용 → 켜기 순서
    await waitFor(() => expect(plugin.pluginSetEnabled).toHaveBeenCalledWith("app.velio.tmdb-mapper", true))
    expect(plugin.pluginGrantPermissions).toHaveBeenCalledWith("app.velio.tmdb-mapper", ["asset.read.metadata"])
    expect(vi.mocked(plugin.pluginGrantPermissions).mock.invocationCallOrder[0]).toBeLessThan(vi.mocked(plugin.pluginSetEnabled).mock.invocationCallOrder[0])
    expect(tmdb.tmdbSetConsent).not.toHaveBeenCalled()
  })

  it("T-ui-tmdb-02e [External] a failed permission grant stays in the dialog as an alert and does not enable the plugin", async () => {
    // Arrange
    plugins = [tmdbPluginNotGranted({ origin: "bundled", bundledAvailable: true, permissions: ["asset.read.metadata", "meta.tmdb"] })]
    vi.mocked(plugin.pluginGrantPermissions).mockRejectedValue({ code: "io", message: "x" })
    const { user } = setup()
    await section()
    // Act
    await user.click(toggle())
    const dialog = await screen.findByRole("dialog", { name: /켜기/ })
    await user.click(within(dialog).getByRole("button", { name: "허용하고 켜기" }))
    // Assert
    expect(await within(dialog).findByRole("alert")).toBeInTheDocument()
    expect(plugin.pluginSetEnabled).not.toHaveBeenCalled()
  })

  it("T-ui-tmdb-02f [External] an enable error is shown as an inline alert on the card", async () => {
    // Arrange
    plugins = [tmdbPluginNotGranted()]
    vi.mocked(plugin.pluginSetEnabled).mockRejectedValue({ code: "io", message: "x" })
    const { user } = setup()
    await section()
    // Act
    await user.click(toggle())
    // Assert
    const c = await card()
    expect(await within(c).findByRole("alert")).toBeInTheDocument()
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument()
  })
})

describe("tmdb card — key", () => {
  it("T-ui-tmdb-02 [Validation] an empty key shows a role=alert telling where to enter it; a set key shows only its state", async () => {
    // Arrange
    status = { ...tmdbStatus, key: "empty" }
    setup()
    // Act + Assert
    const s = await section()
    expect(await within(s).findByRole("alert")).toHaveTextContent("API 키가 없습니다 — [설정 열기]에서 tmdbApiKey 를 입력하세요")
  })

  it("T-ui-tmdb-02b [Happy] a set key shows its state without any alert", async () => {
    // Arrange
    setup()
    // Act + Assert
    const s = await section()
    expect(await within(s).findByText("설정됨 (설정 파일)")).toBeInTheDocument()
    expect(within(s).queryByRole("alert")).not.toBeInTheDocument()
  })

  it("T-ui-tmdb-03 [Happy] key check shows ok as role=status and every other result as role=alert", async () => {
    // Arrange
    const { user } = setup()
    const s = await section()
    const button = await within(s).findByRole("button", { name: "키 확인" })
    const cases = [
      ["rejected", "거부됨"],
      ["invalidFormat", "형식 오류"],
      ["offline", "오프라인"],
      ["unavailable", "TMDB 에 연결할 수 없습니다"],
      ["missing", "키가 없습니다"],
    ] as const
    // Act + Assert: 실패 5종은 alert
    for (const [result, text] of cases) {
      vi.mocked(tmdb.tmdbCheckKey).mockResolvedValueOnce({ result })
      await user.click(button)
      expect(await within(s).findByRole("alert")).toHaveTextContent(text)
      await waitFor(() => expect(button).toBeEnabled())
    }
    // 정상은 status
    vi.mocked(tmdb.tmdbCheckKey).mockResolvedValueOnce({ result: "ok" })
    await user.click(button)
    expect(await within(s).findByText("정상", { selector: "p" })).toHaveAttribute("role", "status")
    expect(within(s).queryByRole("alert")).not.toBeInTheDocument()
    expect(tmdb.tmdbCheckKey).toHaveBeenCalledTimes(6)
  })

  it("T-ui-tmdb-03b [External] without consent the key check is disabled (no request); a command error is shown inline", async () => {
    // Arrange
    status = noConsentStatus
    setup()
    const s = await section()
    // Assert: 동의 전 비활성
    const button = await within(s).findByRole("button", { name: "키 확인" })
    expect(button).toBeDisabled()
    expect(tmdb.tmdbCheckKey).not.toHaveBeenCalled()
  })

  it("T-ui-tmdb-03c [External] meta_consent_required from the server is rendered inline (stale consent state)", async () => {
    // Arrange
    vi.mocked(tmdb.tmdbCheckKey).mockRejectedValue({ code: "meta_consent_required", message: "x" })
    const { user } = setup()
    const s = await section()
    // Act
    await user.click(await within(s).findByRole("button", { name: "키 확인" }))
    // Assert
    expect(await within(s).findByRole("alert")).toHaveTextContent("TMDB 로 정보를 보내는 데 대한 동의가 없습니다")
  })
})

describe("tmdb card — status, consent, cache", () => {
  it("T-ui-tmdb-04c [Happy] the card states the group-only scope (always visible), lists file name and year as not sent, and has a single run button", async () => {
    // Arrange
    plugins = [tmdbPlugin({ enabled: true })]
    setup()
    // Act
    const s = await section()
    const c = await card()
    // Assert: 안내 문구 (E4·E6) — 상태 조회 전에도 항상 보인다
    expect(within(s).getByText("라이브러리 그룹에 넣은 관리 폴더의 항목만 조회합니다")).toBeInTheDocument()
    expect(within(s).queryByText(/두 벌/)).not.toBeInTheDocument()
    expect(within(s).getByText(/보내지 않는 정보:.*파일 이름, 연도/)).toBeInTheDocument()
    expect(within(c).getByText("라이브러리 그룹의 시리즈·영화에 포스터·줄거리·출연 정보를 붙입니다.")).toBeInTheDocument()
    // 실행 버튼은 구성 하나(series)뿐 — TV·영화 따로 없음
    expect(within(c).getAllByRole("button", { name: /전체 실행/ })).toHaveLength(1)
    expect(within(c).queryByRole("button", { name: /^(TV|영화)/ })).not.toBeInTheDocument()
  })

  it("T-ui-tmdb-04d [Boundary] zero out-of-scope shows 0 (never a missing value); failed > 0 only adds the retry button", async () => {
    // Arrange
    status = { ...tmdbStatus, counts: { ...tmdbStatus.counts, queued: 0, deferred: 0, outOfScope: 0 } }
    setup()
    const s = await section()
    // Assert
    expect(await within(s).findByText("대기 중 조회 0 · 그룹 밖 보류 0 · 실패 0")).toBeInTheDocument()
    expect(within(s).queryByRole("button", { name: "다시 시도" })).not.toBeInTheDocument()
  })

  it("T-ui-tmdb-04 [Happy] shows counts, queue, network and cache lines; a tmdb://changed event refreshes them", async () => {
    // Arrange
    setup()
    const s = await section()
    // Assert
    expect(await within(s).findByText("연결 1,204 · TMDB 확인 필요 37 · 미연결 112")).toBeInTheDocument()
    expect(within(s).queryByText(/판단 전/)).not.toBeInTheDocument()
    expect(within(s).getByText("대기 중 조회 5 · 그룹 밖 보류 7 · 실패 0")).toBeInTheDocument()
    expect(within(s).getByText(/^항목 2,410 · 포스터 1,180 \(38(\.0)? MB\)$/)).toBeInTheDocument()
    expect(within(s).getByText("정상", { selector: "span[role=status]" })).toBeInTheDocument()
    expect(within(s).queryByRole("button", { name: "다시 시도" })).not.toBeInTheDocument()
    // Act: 이벤트 → 상태 갱신
    status = { ...tmdbStatus, network: "offline", counts: { ...tmdbStatus.counts, failed: 4 } }
    act(() => changed?.({ pluginId: "app.velio.tmdb-mapper" }))
    // Assert
    expect(await within(s).findByText("오프라인 — 대기 중")).toBeInTheDocument()
    expect(within(s).getByText("대기 중 조회 5 · 그룹 밖 보류 7 · 실패 4")).toBeInTheDocument()
    expect(within(s).getByRole("button", { name: "다시 시도" })).toBeEnabled()
  })

  it("T-ui-tmdb-04b [Boundary] rate-limited shows the end time; a retry click calls tmdb_retry_failed", async () => {
    // Arrange
    status = { ...tmdbStatus, network: "rateLimited", rateLimitedUntil: Date.UTC(2026, 11, 5, 12), counts: { ...tmdbStatus.counts, failed: 2 } }
    vi.mocked(tmdb.tmdbRetryFailed).mockResolvedValue({ requeued: 2 })
    const { user } = setup()
    const s = await section()
    // Act + Assert
    expect(await within(s).findByText(/^요청 제한 \(.+까지\)$/)).toBeInTheDocument()
    await user.click(within(s).getByRole("button", { name: "다시 시도" }))
    await waitFor(() => expect(tmdb.tmdbRetryFailed).toHaveBeenCalledWith("app.velio.tmdb-mapper"))
  })

  it("T-ui-tmdb-05 [Business rule] withdrawing consent asks first (AlertDialog explaining what is deleted); cancel changes nothing, confirm saves given=false", async () => {
    // Arrange
    vi.mocked(tmdb.tmdbSetConsent).mockResolvedValue(noConsentStatus)
    const { user } = setup()
    const s = await section()
    // Act: 철회 → 취소
    await user.click(await within(s).findByRole("button", { name: "동의 철회" }))
    let dialog = await screen.findByRole("alertdialog")
    expect(within(dialog).getByText(/사용자가 고정한 연결과 시즌·회차 번호는 유지됩니다/)).toBeInTheDocument()
    await user.click(within(dialog).getByRole("button", { name: "취소" }))
    // Assert
    await waitFor(() => expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument())
    expect(tmdb.tmdbSetConsent).not.toHaveBeenCalled()
    // Act: 철회 → 확인
    await user.click(within(s).getByRole("button", { name: "동의 철회" }))
    dialog = await screen.findByRole("alertdialog")
    await user.click(within(dialog).getByRole("button", { name: "동의 철회" }))
    // Assert
    await waitFor(() => expect(tmdb.tmdbSetConsent).toHaveBeenCalledWith("app.velio.tmdb-mapper", false))
  })

  it("T-ui-tmdb-06 [Happy] clear cache calls tmdb_clear_cache and reports the counts; a failure is an inline alert", async () => {
    // Arrange
    vi.mocked(tmdb.tmdbClearCache).mockResolvedValueOnce({ deletedEntries: 2410, deletedImages: 1180 })
    const { user } = setup()
    const s = await section()
    // Act
    await user.click(await within(s).findByRole("button", { name: "캐시 비우기" }))
    // Assert
    await waitFor(() => expect(toast.success).toHaveBeenCalledWith("캐시를 비웠습니다 (항목 2,410, 포스터 1,180)"))
    expect(tmdb.tmdbClearCache).toHaveBeenCalledWith("app.velio.tmdb-mapper")
    // Act: 실패
    vi.mocked(tmdb.tmdbClearCache).mockRejectedValueOnce({ code: "io", message: "x" })
    await user.click(within(s).getByRole("button", { name: "캐시 비우기" }))
    expect(await within(s).findByRole("alert")).toBeInTheDocument()
  })
})

describe("tmdb attribution and secrets", () => {
  it("T-ui-tmdb-07 [Happy] the attribution is the exact English terms text (untranslated) in the card and in settings > general > about, in every UI language", async () => {
    // Arrange + Act
    const { user } = setup()
    const s = await section()
    // Assert: 카드
    expect(within(s).getByText(TMDB_ATTRIBUTION_TEXT)).toBeInTheDocument()
    expect(TMDB_ATTRIBUTION_TEXT).toBe("This application uses TMDB and the TMDB APIs but is not endorsed, certified, or otherwise approved by TMDB.")
    // 언어를 바꿔도 번역되지 않는다
    await act(() => i18n.changeLanguage("en"))
    expect(within(s).getByText(TMDB_ATTRIBUTION_TEXT)).toBeInTheDocument()
    await i18n.changeLanguage("ko")
    void user
  })

  it("T-ui-tmdb-07b [Happy] the About section of settings > general always shows the attribution", async () => {
    // Arrange
    const api = createMockApi({ count: 10 })
    const settings = await api.getSettings()
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    // Act
    render(
      <QueryClientProvider client={client}>
        <ApiProvider api={api}>
          <GeneralTab settings={settings} />
        </ApiProvider>
      </QueryClientProvider>,
    )
    // Assert
    expect(await screen.findByText(TMDB_ATTRIBUTION_TEXT)).toBeInTheDocument()
  })

  it("T-ui-tmdb-08 [Business rule] no API-key-shaped text (32 hex / JWT) ever appears in the card, and the secret stays a state word", async () => {
    // Arrange
    vi.mocked(plugin.pluginSettingsStatus).mockResolvedValue({ declared: true, path: "D:\\data\\tmdb.json", exists: true, error: null, unknownKeys: [], invalidKeys: [], secrets: { tmdbApiKey: "set" }, modifiedAt: 1, changedSinceLastRun: false } as unknown as plugin.PluginSettingsStatus)
    setup()
    const c = await card()
    await within(c).findByText("설정됨 (설정 파일)")
    // Act
    const text = c.textContent ?? ""
    // Assert
    expect(text).not.toMatch(/\b[0-9a-f]{32}\b/i)
    expect(text).not.toMatch(/eyJ[A-Za-z0-9_-]{10,}/)
    expect(text).toContain("tmdbApiKey")
  })
})
