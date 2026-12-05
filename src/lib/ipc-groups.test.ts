// Categories: Happy (T-ui-libgrp-01 wrappers) / Boundary (T-ui-libgrp-01 groupId omitted, T-ui-libgrp-02 fixture)
import { invoke } from "@tauri-apps/api/core"
import { beforeEach, describe, expect, it, vi } from "vitest"
import type { LibraryGroup } from "./ipc-contract-groups"
import { libraryGroupCreate, libraryGroupDelete, libraryGroupReorder, libraryGroupsList, libraryGroupUpdate } from "./ipc-groups"
import { structChildren, structNodePath, structTrees } from "./ipc-plugin"
import fixtureJson from "../../src-tauri/src/library_groups_ipc_fixture.json"

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }))
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }))

/** 컴파일 타임 완전성: 계약에 필드가 생기면 이 리터럴이 깨진다 */
const GROUP_KEYS = { groupId: 1, name: 1, sortOrder: 1, folderIds: 1, assetCount: 1 } satisfies Record<keyof LibraryGroup, 1>

const P = "app.velio.series-mapper"

beforeEach(() => {
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockResolvedValue(undefined)
})

describe("library group ipc wrappers", () => {
  const cases: { name: string; call: () => Promise<unknown>; expected: unknown[] }[] = [
    { name: "libraryGroupsList", call: () => libraryGroupsList(), expected: ["library_groups_list"] },
    { name: "libraryGroupCreate", call: () => libraryGroupCreate("TV", [5, 6]), expected: ["library_group_create", { name: "TV", folderIds: [5, 6] }] },
    { name: "libraryGroupUpdate(name)", call: () => libraryGroupUpdate(1, { name: "영화" }), expected: ["library_group_update", { groupId: 1, name: "영화" }] },
    { name: "libraryGroupUpdate(folders)", call: () => libraryGroupUpdate(1, { folderIds: [] }), expected: ["library_group_update", { groupId: 1, folderIds: [] }] },
    { name: "libraryGroupUpdate(empty)", call: () => libraryGroupUpdate(1, {}), expected: ["library_group_update", { groupId: 1 }] },
    { name: "libraryGroupDelete", call: () => libraryGroupDelete(2), expected: ["library_group_delete", { groupId: 2 }] },
    { name: "libraryGroupReorder", call: () => libraryGroupReorder([2, 1]), expected: ["library_group_reorder", { groupIds: [2, 1] }] },
  ]

  it("T-ui-libgrp-01 [Happy] each wrapper invokes the exact command with the exact camelCase args and omits unset patch keys", async () => {
    for (const c of cases) {
      // Arrange
      vi.mocked(invoke).mockReset()
      const value = { marker: c.name }
      vi.mocked(invoke).mockResolvedValue(value)
      // Act
      const got = await c.call()
      // Assert
      expect(vi.mocked(invoke).mock.calls, c.name).toEqual([c.expected])
      expect(got, c.name).toBe(value)
    }
  })

  it("T-ui-libgrp-01b [External] a rejected invoke propagates the CommandError unchanged", async () => {
    const err = { code: "already_registered", message: "name" }
    for (const c of cases) {
      vi.mocked(invoke).mockReset()
      vi.mocked(invoke).mockRejectedValueOnce(err)
      await expect(c.call(), c.name).rejects.toBe(err)
    }
  })

  it("T-ui-libgrp-01c [Boundary] struct wrappers omit the groupId key when it is null/undefined (global wire payload unchanged) and send it otherwise", async () => {
    // Act
    await structTrees()
    await structTrees(null)
    await structTrees(3)
    await structChildren(P, "tv", null, null, 100)
    await structChildren(P, "tv", 7, "100", 50, null)
    await structChildren(P, "tv", 7, null, 50, 3)
    await structNodePath(P, "tv", 7)
    await structNodePath(P, "tv", 7, undefined)
    await structNodePath(P, "tv", 7, 3)
    // Assert
    expect(vi.mocked(invoke).mock.calls).toEqual([
      ["struct_trees"],
      ["struct_trees"],
      ["struct_trees", { groupId: 3 }],
      ["struct_children", { pluginId: P, providerId: "tv", nodeId: null, cursor: null, limit: 100 }],
      ["struct_children", { pluginId: P, providerId: "tv", nodeId: 7, cursor: "100", limit: 50 }],
      ["struct_children", { pluginId: P, providerId: "tv", nodeId: 7, cursor: null, limit: 50, groupId: 3 }],
      ["struct_node_path", { pluginId: P, providerId: "tv", nodeId: 7 }],
      ["struct_node_path", { pluginId: P, providerId: "tv", nodeId: 7 }],
      ["struct_node_path", { pluginId: P, providerId: "tv", nodeId: 7, groupId: 3 }],
    ])
  })
})

describe("library group shared fixture", () => {
  it("T-ui-libgrp-02 [Boundary] the Rust fixture loads and its keys equal the LibraryGroup type", () => {
    // Arrange
    const fx = fixtureJson as unknown as { libraryGroup: LibraryGroup }
    // Assert: 로드됐는가(상대 경로 import — 빈 결과로 조용히 통과하지 않게)
    expect(fx.libraryGroup).toBeDefined()
    expect(Object.keys(fx.libraryGroup).sort()).toEqual(Object.keys(GROUP_KEYS).sort())
    expect(typeof fx.libraryGroup.groupId).toBe("number")
    expect(typeof fx.libraryGroup.name).toBe("string")
    expect(fx.libraryGroup.folderIds.every((x) => typeof x === "number")).toBe(true)
    expect(typeof fx.libraryGroup.assetCount).toBe("number")
  })
})
