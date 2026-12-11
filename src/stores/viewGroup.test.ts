// Categories: Business rule (T-ui-libgrp-03, T-ui-libgrp-04)
import { beforeEach, describe, expect, it } from "vitest"
import { sameView } from "@/components/shell/SidebarParts"
import { viewSection } from "@/components/shell/railSections"
import { DEFAULT_FILTERS, STRUCT_SORT, effectiveFilters, requestSort, resetAllStores, seriesGroupIdOf, useSearchStore, type SidebarView } from "@/stores"

const P = "app.velio.series-mapper"

beforeEach(() => resetAllStores())

describe("group view state", () => {
  it("T-ui-libgrp-03 [Business rule] effectiveFilters adds groupId for a group view and for a group struct node, never into the store filters", () => {
    // Arrange
    const group: SidebarView = { kind: "group", groupId: 4 }
    const inGroup: SidebarView = { kind: "structNode", pluginId: P, providerId: "series", node: 9, groupId: 4 }
    const global: SidebarView = { kind: "structNode", pluginId: P, providerId: "series", node: 9 }
    // Act
    useSearchStore.getState().setView(group)
    const f1 = effectiveFilters(group, { ...DEFAULT_FILTERS, mediaTypes: ["video"], favoritesOnly: true })
    const f2 = effectiveFilters(inGroup, { ...DEFAULT_FILTERS, favoritesOnly: true, mediaTypes: ["video"] })
    const f3 = effectiveFilters(global, DEFAULT_FILTERS)
    // Assert: 그룹 보기는 사용자 필터를 유지하고 groupId 만 더한다
    expect(f1).toMatchObject({ groupId: 4, mediaTypes: ["video"], favoritesOnly: true })
    // 그룹 안 구성 노드는 구성 필터 + groupId (다른 사용자 필터는 싣지 않는다)
    expect(f2).toMatchObject({ groupId: 4, structNode: { pluginId: P, providerId: "series", node: 9 }, favoritesOnly: false, mediaTypes: ["video"] })
    // 전역 구성 노드에는 groupId 키 자체가 없다
    expect("groupId" in f3).toBe(false)
    // 스토어 filters 에는 groupId 가 들어가지 않는다 (최근 검색 기록 미저장)
    expect("groupId" in useSearchStore.getState().filters).toBe(false)
    expect(useSearchStore.getState().filters).toEqual(DEFAULT_FILTERS)
  })

  it("T-ui-libgrp-03b [Business rule] a group view keeps the user sort, a group struct node pins structOrder, and leaving restores the previous sort", () => {
    // Arrange
    const s = useSearchStore.getState()
    s.setSort({ field: "name", direction: "asc" })
    // Act + Assert: 그룹 보기 = 사용자 정렬
    s.setView({ kind: "group", groupId: 1 })
    expect(requestSort(useSearchStore.getState().view, useSearchStore.getState().filters, useSearchStore.getState().sort)).toEqual({ field: "name", direction: "asc" })
    // 그룹 안 구성 노드 = structOrder 고정
    s.setView({ kind: "structNode", pluginId: P, providerId: "series", node: 2, groupId: 1 })
    expect(useSearchStore.getState().sort).toEqual(STRUCT_SORT)
    // 그룹 보기로 돌아오면 정렬이 복원된다
    s.setView({ kind: "group", groupId: 1 })
    expect(useSearchStore.getState().sort).toEqual({ field: "name", direction: "asc" })
  })

  it("T-ui-libgrp-04 [Business rule] sameView and viewSection tell the global tree apart from a group tree", () => {
    // Arrange
    const global: SidebarView = { kind: "structNode", pluginId: P, providerId: "series", node: 9 }
    const inGroup: SidebarView = { ...global, groupId: 4 }
    // Assert
    expect(sameView(global, inGroup)).toBe(false)
    expect(sameView(inGroup, { ...global, groupId: 4 })).toBe(true)
    expect(sameView({ kind: "group", groupId: 1 }, { kind: "group", groupId: 2 })).toBe(false)
    expect(viewSection({ kind: "group", groupId: 1 })).toBe("library")
  })
  it("T-ui-series-14 [Business rule] a group view without mode is the series grid, mode files is the file gallery; both share the same request filters and keep the user sort", () => {
    // Arrange
    const series: SidebarView = { kind: "group", groupId: 4 }
    const files: SidebarView = { kind: "group", groupId: 4, mode: "files" }
    const s = useSearchStore.getState()
    s.setSort({ field: "name", direction: "asc" })
    // Assert: 시리즈 보기 판정 — 그룹 id, 파일 보기·다른 보기는 null
    expect(seriesGroupIdOf(series)).toBe(4)
    expect(seriesGroupIdOf(files)).toBeNull()
    expect(seriesGroupIdOf({ kind: "all" })).toBeNull()
    expect(seriesGroupIdOf({ kind: "structNode", pluginId: P, providerId: "series", node: 1, groupId: 4 })).toBeNull()
    // 두 보기는 서로 다른 보기이고 같은 구간(라이브러리)에 속한다
    expect(sameView(series, files)).toBe(false)
    expect(viewSection(files)).toBe("library")
    // 파일 보기 요청은 기존 그룹 보기와 같다 (groupId 필터, mode 는 요청에 실리지 않는다)
    expect(effectiveFilters(files, DEFAULT_FILTERS)).toEqual(effectiveFilters(series, DEFAULT_FILTERS))
    expect(effectiveFilters(files, DEFAULT_FILTERS)).toMatchObject({ groupId: 4 })
    // 전환해도 정렬은 그대로
    s.setView(files)
    s.setView(series)
    expect(useSearchStore.getState().sort).toEqual({ field: "name", direction: "asc" })
  })
})
