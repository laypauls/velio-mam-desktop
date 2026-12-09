// Categories: Happy (T-ui-psettings-02, 07) / Boundary (01 not declared, 09 status query failure) / Business rule (06 re-run gate, 08 secrets never shown) / External (03 revealed, 04 open failure) / Validation (05 syntax error, 10 locale keys)
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { cleanup, render, screen, waitFor, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { toast } from "sonner"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import i18n from "@/i18n"
import { ApiProvider } from "@/lib/api"
import { createMockApi } from "@/lib/api/mock"
import * as ipc from "@/lib/ipc-plugin"
import type { PluginInfo, PluginSettingsStatus } from "@/lib/ipc-plugin"
import ko from "../../i18n/locales/ko.json"
import { PluginsTab } from "./PluginsTab"

vi.mock("sonner", () => ({ toast: { error: vi.fn(), success: vi.fn(), info: vi.fn() } }))
vi.mock("@/lib/ipc-plugin", () => ({
  pluginList: vi.fn(),
  pluginTaskCounts: vi.fn(),
  pluginSetEnabled: vi.fn(),
  pluginRunAll: vi.fn(),
  pluginSettingsStatus: vi.fn(),
  pluginOpenSettings: vi.fn(),
  onPluginChanged: vi.fn(),
}))

const ID = "app.velio.series-mapper"
const SECRET_VALUE = "sk-live-0123456789abcdef"
const provider = (id: string, title: string): PluginInfo["providers"][number] => ({
  id, title, kind: "structure", assetKinds: ["video"], fileExtension: null, structure: { maxDepth: 2, minMembers: 1, minConfidence: 0.6, usesSiblings: true, shape: null }, enrichment: null,
})
const base: PluginInfo = {
  id: ID, version: "1.0.2", displayName: "시리즈 맵핑", description: null, status: "ok", enabled: true, unsigned: true,
  permissions: [], granted: [], commands: [], providers: [provider("tv", "TV 시리즈"), provider("movie", "영화")],
  installedAt: 1, workerAvailable: true, scope: { mode: "all" }, origin: "user", bundledAvailable: false,
  retiredInto: null, mergeNotice: null, order: 100,
}
const NOT_DECLARED: PluginSettingsStatus = { declared: false, path: null, exists: false, error: null, unknownKeys: [], invalidKeys: [], secrets: {}, modifiedAt: null, changedSinceLastRun: false }
const PATH = "D:\\MAMData\\plugin-data\\app.velio.series-mapper\\settings.json"
const declared = (extra: Partial<PluginSettingsStatus> = {}): PluginSettingsStatus => ({ ...NOT_DECLARED, declared: true, path: PATH, exists: true, ...extra })

let plugin: PluginInfo = base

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

beforeEach(async () => {
  await i18n.changeLanguage("ko")
  plugin = base
  vi.mocked(ipc.pluginList).mockImplementation(() => Promise.resolve([plugin]))
  vi.mocked(ipc.pluginTaskCounts).mockResolvedValue([])
  vi.mocked(ipc.onPluginChanged).mockResolvedValue(() => undefined)
  vi.mocked(ipc.pluginSettingsStatus).mockResolvedValue(NOT_DECLARED)
  vi.mocked(ipc.pluginRunAll).mockResolvedValue({ started: true })
})

afterEach(() => {
  vi.clearAllMocks()
  cleanup()
})

const card = async () => within(await screen.findByRole("listitem"))

describe("settings > plugins > settings file", () => {
  it("T-ui-psettings-01 [Boundary] a plugin that does not declare settings shows no button and no path", async () => {
    // Arrange / Act
    setup()
    const c = await card()
    await waitFor(() => expect(ipc.pluginSettingsStatus).toHaveBeenCalledWith(ID))
    // Assert
    expect(c.queryByRole("button", { name: "설정 열기" })).not.toBeInTheDocument()
    expect(c.queryByText(/설정 파일:/)).not.toBeInTheDocument()
    expect(c.getAllByRole("button", { name: /전체 실행/ }).length).toBeGreaterThan(0)
  })

  it("T-ui-psettings-02 [Happy] a declared plugin shows the path; clicking 설정 열기 opens it by plugin id and refetches the status", async () => {
    // Arrange
    vi.mocked(ipc.pluginSettingsStatus).mockResolvedValue(declared())
    vi.mocked(ipc.pluginOpenSettings).mockResolvedValue({ action: "opened", path: PATH })
    const { user } = setup()
    const c = await card()
    expect(await c.findByText(`설정 파일: ${PATH}`)).toBeInTheDocument()
    const before = vi.mocked(ipc.pluginSettingsStatus).mock.calls.length
    // Act
    await user.click(await c.findByRole("button", { name: "설정 열기" }))
    // Assert
    await waitFor(() => expect(ipc.pluginOpenSettings).toHaveBeenCalledWith(ID))
    await waitFor(() => expect(vi.mocked(ipc.pluginSettingsStatus).mock.calls.length).toBeGreaterThan(before))
    expect(toast.info).not.toHaveBeenCalled()
  })

  it("T-ui-psettings-03 [External] a revealed result (no associated editor) shows the info toast", async () => {
    // Arrange
    vi.mocked(ipc.pluginSettingsStatus).mockResolvedValue(declared())
    vi.mocked(ipc.pluginOpenSettings).mockResolvedValue({ action: "revealed", path: PATH })
    const { user } = setup()
    const c = await card()
    // Act
    await user.click(await c.findByRole("button", { name: "설정 열기" }))
    // Assert
    await waitFor(() => expect(toast.info).toHaveBeenCalledWith("연결된 편집기가 없어 탐색기에서 파일 위치를 열었습니다."))
  })

  it("T-ui-psettings-04 [External] an open failure shows the errors.io text in the card alert", async () => {
    // Arrange
    vi.mocked(ipc.pluginSettingsStatus).mockResolvedValue(declared())
    vi.mocked(ipc.pluginOpenSettings).mockRejectedValue({ code: "io", message: "file operation failed" })
    const { user } = setup()
    const c = await card()
    // Act
    await user.click(await c.findByRole("button", { name: "설정 열기" }))
    // Assert
    expect(await c.findByRole("alert")).toHaveTextContent("파일 입출력 중 오류가 발생했습니다.")
  })

  it("T-ui-psettings-05 [Validation] a syntax error shows an alert naming the line; a line-less kind uses its own text", async () => {
    // Arrange
    vi.mocked(ipc.pluginSettingsStatus).mockResolvedValue(declared({ error: { kind: "syntax", line: 12, column: 3 } }))
    setup()
    const c = await card()
    // Assert
    expect(await c.findByRole("alert")).toHaveTextContent("설정 파일 오류: 12번째 줄 근처 — 기본값으로 동작 중")
    cleanup()
    // Arrange (too large)
    vi.mocked(ipc.pluginSettingsStatus).mockResolvedValue(declared({ error: { kind: "tooLarge", line: null, column: null } }))
    setup()
    expect(await (await card()).findByRole("alert")).toHaveTextContent("설정 파일이 64 KiB 를 넘습니다")
  })

  it("T-ui-psettings-06 [Business rule] changed shows 설정이 바뀌었습니다 and 전체 다시 실행 runs every runnable provider; disabled when the plugin is off", async () => {
    // Arrange
    vi.mocked(ipc.pluginSettingsStatus).mockResolvedValue(declared({ changedSinceLastRun: true }))
    const { user } = setup()
    const c = await card()
    expect(await c.findByText("설정이 바뀌었습니다")).toBeInTheDocument()
    // Act
    await user.click(c.getByRole("button", { name: "전체 다시 실행" }))
    // Assert
    await waitFor(() => expect(ipc.pluginRunAll).toHaveBeenCalledTimes(2))
    expect(vi.mocked(ipc.pluginRunAll).mock.calls).toEqual([[ID, "tv"], [ID, "movie"]])
    // Arrange (plugin off)
    cleanup()
    plugin = { ...base, enabled: false }
    setup()
    // Assert
    expect(await (await card()).findByRole("button", { name: "전체 다시 실행" })).toBeDisabled()
  })

  it("T-ui-psettings-06b [External] a failing provider run stops the sequence and shows the error in the card alert", async () => {
    // Arrange
    vi.mocked(ipc.pluginSettingsStatus).mockResolvedValue(declared({ changedSinceLastRun: true }))
    vi.mocked(ipc.pluginRunAll).mockRejectedValue({ code: "plugin_disabled", message: "x" })
    const { user } = setup()
    const c = await card()
    // Act
    await user.click(await c.findByRole("button", { name: "전체 다시 실행" }))
    // Assert
    expect(await c.findByRole("alert")).toBeInTheDocument()
    expect(ipc.pluginRunAll).toHaveBeenCalledTimes(1)
  })

  it("T-ui-psettings-07 [Happy] unknown keys, invalid keys and the not-yet-created notice are shown", async () => {
    // Arrange
    vi.mocked(ipc.pluginSettingsStatus).mockResolvedValue(declared({ exists: false, unknownKeys: ["minConfidenc"], invalidKeys: ["extraNoise"] }))
    setup()
    const c = await card()
    // Assert
    expect(await c.findByText("아직 없음 — [설정 열기]를 누르면 만들어집니다")).toBeInTheDocument()
    expect(c.getByText('알 수 없는 항목 1개: "minConfidenc"')).toBeInTheDocument()
    expect(c.getByText("형식이 맞지 않아 기본값을 쓰는 항목: extraNoise")).toBeInTheDocument()
    expect(c.queryByRole("alert")).not.toBeInTheDocument()
  })

  it("T-ui-psettings-08 [Business rule] secret items show 설정됨/비어 있음 and the plaintext notice, never a value", async () => {
    // Arrange — 계약에 값 필드가 없다(이름 → "set" | "empty" 만). 화면에 값 형태 문자열이 없는지 단언한다
    vi.mocked(ipc.pluginSettingsStatus).mockResolvedValue(declared({ secrets: { tmdbApiKey: "set", otherKey: "empty" } }))
    setup()
    const c = await card()
    // Assert
    expect(await c.findByText("tmdbApiKey 설정됨")).toBeInTheDocument()
    expect(c.getByText("otherKey 비어 있음")).toBeInTheDocument()
    expect(c.getByText("비밀 항목은 이 파일에 평문으로 저장되며 DB 백업에 포함되지 않습니다.")).toBeInTheDocument()
    expect(document.body.textContent).not.toContain(SECRET_VALUE)
  })

  it("T-ui-psettings-09 [Boundary] a failing status query renders no settings area and leaves the card's other buttons working", async () => {
    // Arrange
    vi.mocked(ipc.pluginSettingsStatus).mockRejectedValue({ code: "internal", message: "x" })
    const { user } = setup()
    const c = await card()
    await waitFor(() => expect(ipc.pluginSettingsStatus).toHaveBeenCalled())
    // Assert
    expect(c.queryByRole("button", { name: "설정 열기" })).not.toBeInTheDocument()
    expect(c.queryByRole("alert")).not.toBeInTheDocument()
    // Act — 다른 기능은 그대로
    await user.click(c.getAllByRole("button", { name: /전체 실행/ })[0])
    await waitFor(() => expect(ipc.pluginRunAll).toHaveBeenCalledWith(ID, "tv"))
  })

  it("T-ui-psettings-11 [Happy] window focus refetches the status (changed appears) and the listener is removed on unmount", async () => {
    // Arrange
    const add = vi.spyOn(window, "addEventListener")
    const remove = vi.spyOn(window, "removeEventListener")
    vi.mocked(ipc.pluginSettingsStatus)
      .mockResolvedValueOnce(declared({ changedSinceLastRun: false }))
      .mockResolvedValue(declared({ changedSinceLastRun: true }))
    setup()
    const c = await card()
    await c.findByRole("button", { name: "설정 열기" })
    expect(c.queryByText(/설정이 바뀌었습니다/)).not.toBeInTheDocument()
    const before = vi.mocked(ipc.pluginSettingsStatus).mock.calls.length
    // Act
    window.dispatchEvent(new Event("focus"))
    // Assert
    expect(await c.findByText(/설정이 바뀌었습니다/)).toBeInTheDocument()
    expect(vi.mocked(ipc.pluginSettingsStatus).mock.calls.length).toBe(before + 1)
    // Act — 언마운트하면 같은 처리기를 해제한다
    const handler = add.mock.calls.find(([type]) => type === "focus")?.[1]
    expect(handler).toBeDefined()
    cleanup()
    expect(remove.mock.calls.some(([type, fn]) => type === "focus" && fn === handler)).toBe(true)
    const after = vi.mocked(ipc.pluginSettingsStatus).mock.calls.length
    window.dispatchEvent(new Event("focus"))
    expect(vi.mocked(ipc.pluginSettingsStatus).mock.calls.length).toBe(after)
    add.mockRestore()
    remove.mockRestore()
  })

  it("T-ui-psettings-11b [External] a failing refetch on focus keeps the previous status and does not crash", async () => {
    // Arrange
    vi.mocked(ipc.pluginSettingsStatus)
      .mockResolvedValueOnce(declared({ changedSinceLastRun: true }))
      .mockRejectedValue({ code: "internal", message: "x" })
    setup()
    const c = await card()
    await c.findByText(/설정이 바뀌었습니다/)
    // Act
    window.dispatchEvent(new Event("focus"))
    await waitFor(() => expect(vi.mocked(ipc.pluginSettingsStatus).mock.calls.length).toBe(2))
    // Assert
    expect(c.getByText(/설정이 바뀌었습니다/)).toBeInTheDocument()
    expect(c.getByRole("button", { name: "설정 열기" })).toBeInTheDocument()
  })

  it("T-ui-psettings-10 [Validation] the 18 new keys exist in ko and all five bundled locale files", () => {
    // Arrange
    const SETTINGS_KEYS = ["open", "path", "notCreated", "revealed", "errorSyntax", "errorTooLarge", "errorNotObject", "errorNotUtf8", "errorUnreadable", "changed", "runAgain", "unknownKeys", "invalidKeys", "secretsLabel", "secretSet", "secretEmpty", "plaintextNote"]
    type Plugins = { settingsFile?: Record<string, unknown>; uninstall?: Record<string, unknown> }
    const packs = import.meta.glob<{ settings: { plugins: Plugins } }>("../../../src-tauri/locales/*.json", { import: "default", eager: true })
    const all: Record<string, Plugins> = { ko: (ko as unknown as { settings: { plugins: Plugins } }).settings.plugins }
    for (const [file, json] of Object.entries(packs)) all[file.replace(/^.*\/(\w+)\.json$/, "$1")] = json.settings.plugins
    // Assert
    expect(Object.keys(all).sort()).toEqual(["de", "en", "es", "fr", "ja", "ko"])
    for (const [lang, p] of Object.entries(all)) {
      for (const k of SETTINGS_KEYS) expect(typeof p.settingsFile?.[k], `${lang}.settingsFile.${k}`).toBe("string")
      expect(typeof p.uninstall?.filesNote, `${lang}.uninstall.filesNote`).toBe("string")
    }
  })
})
