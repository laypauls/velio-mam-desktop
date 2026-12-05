// Categories: Happy (T-ui-ipc-psettings-01) / Boundary (declared=false shape) / Validation (camelCase key set, issue kinds) / External (rejection propagates)
import { invoke } from "@tauri-apps/api/core"
import { beforeEach, describe, expect, it, vi } from "vitest"
import { pluginOpenSettings, pluginSettingsStatus, type PluginSettingsIssueKind, type PluginSettingsOpenResult, type PluginSettingsStatus } from "./ipc-plugin"
import fixtureJson from "../../src-tauri/src/plugin_ipc_fixture.json"

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }))
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }))

/** 공유 픽스처 — Rust 쪽 `t_ipc_psettings_01` 이 같은 파일을 검증한다 */
const fixture = fixtureJson as unknown as {
  pluginSettingsStatus: PluginSettingsStatus
  pluginSettingsStatusUndeclared: PluginSettingsStatus
  pluginSettingsOpenResult: PluginSettingsOpenResult
  pluginSettingsOpenResultRevealed: PluginSettingsOpenResult
  pluginSettingsIssueKinds: PluginSettingsIssueKind[]
}

/** 컴파일 타임 완전성: 계약에 필드가 생기면 이 리터럴이 깨진다 */
const STATUS_KEYS: Record<keyof PluginSettingsStatus, true> = {
  declared: true, path: true, exists: true, error: true, unknownKeys: true, invalidKeys: true, secrets: true, modifiedAt: true, changedSinceLastRun: true,
}
const ISSUE_KINDS: Record<PluginSettingsIssueKind, true> = { syntax: true, tooLarge: true, notObject: true, notUtf8: true, unreadable: true }
const keysOf = (o: object) => Object.keys(o).sort()

beforeEach(() => {
  vi.mocked(invoke).mockReset()
})

describe("plugin settings ipc wrappers", () => {
  it("T-ui-ipc-psettings-01 [Happy] wrappers invoke the exact command with { pluginId } and return the server value in the contract shape", async () => {
    // Arrange
    vi.mocked(invoke).mockResolvedValueOnce(fixture.pluginSettingsStatus).mockResolvedValueOnce(fixture.pluginSettingsOpenResult)
    // Act
    const status = await pluginSettingsStatus("a.b")
    const opened = await pluginOpenSettings("a.b")
    // Assert
    expect(vi.mocked(invoke).mock.calls).toEqual([
      ["plugin_settings_status", { pluginId: "a.b" }],
      ["plugin_open_settings", { pluginId: "a.b" }],
    ])
    expect(status).toBe(fixture.pluginSettingsStatus)
    expect(opened).toBe(fixture.pluginSettingsOpenResult)
    expect(keysOf(fixture.pluginSettingsStatus)).toEqual(keysOf(STATUS_KEYS))
    expect(keysOf(fixture.pluginSettingsOpenResult)).toEqual(["action", "path"])
    expect(keysOf(fixture.pluginSettingsStatus.error ?? {})).toEqual(["column", "kind", "line"])
    expect(Object.keys(ISSUE_KINDS)).toContain(fixture.pluginSettingsStatus.error?.kind)
    expect(keysOf(fixture.pluginSettingsStatusUndeclared)).toEqual(keysOf(STATUS_KEYS))
    expect(keysOf(fixture.pluginSettingsOpenResultRevealed)).toEqual(["action", "path"])
    expect(fixture.pluginSettingsOpenResultRevealed.action).toBe("revealed")
    expect([...fixture.pluginSettingsIssueKinds].sort()).toEqual(Object.keys(ISSUE_KINDS).sort())
  })

  it("T-ui-ipc-psettings-01b [External] a rejected invoke propagates the CommandError unchanged", async () => {
    // Arrange
    const err = { code: "not_found", message: "plugin settings are not declared" }
    vi.mocked(invoke).mockRejectedValue(err)
    // Act / Assert
    await expect(pluginSettingsStatus("a.b")).rejects.toBe(err)
    await expect(pluginOpenSettings("a.b")).rejects.toBe(err)
  })
})
