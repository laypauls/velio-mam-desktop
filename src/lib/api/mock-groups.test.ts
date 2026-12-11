// Categories: Happy (T-ui-libgrp-16 CRUD, filter) / Validation (name, folderIds, groupIds) / Business rule (hidden folder, struct scope) / Boundary (empty folders)
import { describe, expect, it } from "vitest"
import { DEFAULT_FILTERS, DEFAULT_SORT, STRUCT_SORT } from "@/stores"
import { createMockApi } from "./mock"
import { MOCK_STRUCT_PLUGIN } from "./mock-struct"

const mk = () => createMockApi({ count: 1500, seed: 3 })
const page = (api: ReturnType<typeof mk>, filters: object, sort = DEFAULT_SORT) =>
  api.searchAssets({ query: "", filters: { ...DEFAULT_FILTERS, ...filters }, sort, limit: 50, cursor: null })

describe("mock library groups", () => {
  it("T-ui-libgrp-16 [Happy] create/list/update/delete/reorder keep order, folderIds and assetCount; delete is group-only", async () => {
    // Arrange
    const api = mk()
    const total = (await page(api, {})).total
    // Act
    const tv = await api.libraryGroupCreate("  TV  ", [2, 1, 2])
    const movie = await api.libraryGroupCreate("영화", [3])
    // Assert: trim·중복 제거·정렬, sortOrder = max+1
    expect(tv).toMatchObject({ groupId: 1, name: "TV", sortOrder: 0, folderIds: [1, 2] })
    expect(movie.sortOrder).toBe(1)
    const all = await api.libraryGroupsList()
    expect(all.map((g) => g.name)).toEqual(["TV", "영화"])
    // 파일 없음 제외 + 숨김 폴더 제외 = 그룹 갤러리 기본 필터 total
    expect((await page(api, { groupId: 1 })).total).toBe(tv.assetCount)
    // 폴더 전체 교체 + 이름 변경
    const upd = await api.libraryGroupUpdate(1, { name: "tv", folderIds: [2] })
    expect(upd).toMatchObject({ name: "tv", folderIds: [2] })
    expect((await page(api, { groupId: 1 })).total).toBe(upd.assetCount)
    // 재정렬
    await api.libraryGroupReorder([2, 1])
    expect((await api.libraryGroupsList()).map((g) => g.groupId)).toEqual([2, 1])
    // 삭제는 그룹만 — 전체 미디어는 그대로
    await api.libraryGroupDelete(1)
    expect((await api.libraryGroupsList()).map((g) => g.groupId)).toEqual([2])
    expect((await page(api, {})).total).toBe(total)
    await expect(page(api, { groupId: 1 })).rejects.toMatchObject({ code: "not_found" })
  })

  it("T-ui-libgrp-16b [Validation] name/folderIds/groupIds errors use the backend codes", async () => {
    // Arrange
    const api = mk()
    await api.libraryGroupCreate("TV", [1])
    // Assert
    await expect(api.libraryGroupCreate("   ", [1])).rejects.toMatchObject({ code: "invalid_input", message: "name" })
    await expect(api.libraryGroupCreate("x".repeat(65), [1])).rejects.toMatchObject({ code: "invalid_input", message: "name" })
    await expect(api.libraryGroupCreate("tv", [1])).rejects.toMatchObject({ code: "already_registered" })
    await expect(api.libraryGroupCreate("Ok", [99])).rejects.toMatchObject({ code: "invalid_input", message: "folderIds" })
    await expect(api.libraryGroupCreate("Ok", [0])).rejects.toMatchObject({ code: "invalid_input", message: "folderIds" })
    await expect(api.libraryGroupUpdate(7, { name: "A" })).rejects.toMatchObject({ code: "not_found" })
    await expect(api.libraryGroupDelete(7)).rejects.toMatchObject({ code: "not_found" })
    await expect(api.libraryGroupReorder([1, 2])).rejects.toMatchObject({ code: "invalid_input", message: "groupIds" })
    // 자기 이름의 대소문자만 바꾸는 것은 허용
    await expect(api.libraryGroupUpdate(1, { name: "tv" })).resolves.toMatchObject({ name: "tv" })
  })

  it("T-ui-libgrp-16c [Business rule] a hidden linked folder keeps the link but drops out of the group; zero folders is an empty group", async () => {
    // Arrange
    const api = mk()
    const g = await api.libraryGroupCreate("All", [1, 2])
    const empty = await api.libraryGroupCreate("Empty", [])
    // Act
    await api.setFolderHidden(2, true)
    // Assert
    const [after] = await api.libraryGroupsList()
    expect(after.folderIds).toEqual([1, 2])
    expect(after.assetCount).toBeLessThan(g.assetCount)
    expect(empty.assetCount).toBe(0)
    expect((await page(api, { groupId: empty.groupId })).total).toBe(0)
  })

  it("T-ui-libgrp-16d [Business rule] struct trees/children/path and the struct-node gallery are scoped to the group's folders", async () => {
    // Arrange: 영상은 대부분 폴더 2 에 있다
    const api = mk()
    const g = await api.libraryGroupCreate("Videos", [2])
    const none = await api.libraryGroupCreate("Photos only", [1])
    const P = MOCK_STRUCT_PLUGIN
    // Act
    const globalTv = (await api.structTrees()).find((t) => t.providerId === "tv")
    const groupTv = (await api.structTrees(g.groupId)).find((t) => t.providerId === "tv")
    const photoTv = (await api.structTrees(none.groupId)).find((t) => t.providerId === "tv")
    const gallery = await page(api, { groupId: g.groupId, structNode: { pluginId: P, providerId: "tv", node: "unclassified" } }, STRUCT_SORT)
    // Assert
    expect(groupTv?.unclassified).toBeLessThanOrEqual(globalTv?.unclassified ?? 0)
    expect(groupTv?.unclassified).toBeGreaterThan(0)
    expect(photoTv?.unclassified ?? 0).toBeLessThan(groupTv?.unclassified ?? 0)
    // 집계 건수 = 그룹 ∩ 노드 갤러리 total
    expect(gallery.total).toBe(groupTv?.unclassified)
    // 그룹 안 자식 노드 건수는 전역 이하, 없는 그룹은 not_found
    const globalKids = await api.structChildren(P, "tv", null, null, 100)
    const groupKids = await api.structChildren(P, "tv", null, null, 100, g.groupId)
    expect(groupKids.items.length).toBeLessThanOrEqual(globalKids.items.length)
    for (const n of groupKids.items) expect(n.count).toBeLessThanOrEqual(globalKids.items.find((x) => x.nodeId === n.nodeId)?.count ?? 0)
    await expect(api.structTrees(99)).rejects.toMatchObject({ code: "not_found" })
    await expect(api.structNodePath(P, "tv", 1, 99)).rejects.toMatchObject({ code: "not_found" })
  })
})
