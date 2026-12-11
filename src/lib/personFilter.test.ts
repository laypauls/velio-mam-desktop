// Categories: Happy (T-ui-pf-01) / Boundary (T-ui-pf-02 empty, 03 limit) / Business rule (T-ui-pf-04 stale ids)
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import { toast } from "sonner"
import "@/i18n"
import { activeFilterCount, DEFAULT_FILTERS, resetAllStores, useSearchStore } from "@/stores"
import { dropStalePersonFilters } from "./dropStalePersonFilters"
import { MAX_PERSON_FILTERS } from "./ipc-contract-faces"
import { nextPersonIds, personIdsOrUndefined } from "./personFilter"

vi.mock("sonner", () => ({ Toaster: () => null, toast: { error: vi.fn(), success: vi.fn(), info: vi.fn(), warning: vi.fn() } }))

beforeEach(() => resetAllStores())
afterEach(() => vi.clearAllMocks())

describe("person filter helpers", () => {
  it("T-ui-pf-01 [Happy] plain pick replaces, additive pick appends, picking a selected id removes it", () => {
    // Arrange + Act + Assert
    expect(nextPersonIds([1, 2], 3, false)).toEqual([3])
    expect(nextPersonIds([1], 2, true)).toEqual([1, 2])
    expect(nextPersonIds([1, 2], 1, true)).toEqual([2])
    expect(nextPersonIds([1], 1, false)).toEqual([])
  })

  it("T-ui-pf-02 [Boundary] an empty list becomes undefined so the filter JSON has no personIds key", () => {
    // Arrange
    const empty = { ...DEFAULT_FILTERS, personIds: personIdsOrUndefined([]) }
    const one = { ...DEFAULT_FILTERS, personIds: personIdsOrUndefined([4]) }
    // Assert
    expect(JSON.stringify(empty)).not.toContain("personIds")
    expect(JSON.stringify(one)).toContain('"personIds":[4]')
    expect(activeFilterCount(empty)).toBe(0)
    expect(activeFilterCount(one)).toBe(1)
  })

  it("T-ui-pf-03 [Boundary] additive pick past the server limit is refused instead of sending an invalid request", () => {
    // Arrange
    const full = Array.from({ length: MAX_PERSON_FILTERS }, (_, i) => i + 1)
    // Act + Assert
    expect(nextPersonIds(full, 999, true)).toBe("limit")
    expect(nextPersonIds(full, 999, false)).toEqual([999])
    expect(nextPersonIds(full, 1, true)).toHaveLength(MAX_PERSON_FILTERS - 1)
  })

  it("T-ui-pf-04 [Business rule] removed persons are dropped (with a notice); a merge target replaces the source; unrelated ids stay", () => {
    // Arrange
    useSearchStore.getState().patchFilters({ personIds: [1, 2, 3] })
    // Act 1: 병합 — 2 가 4 로
    expect(dropStalePersonFilters([2], 4)).toBe(1)
    // Assert 1
    expect(useSearchStore.getState().filters.personIds).toEqual([1, 3, 4])
    expect(toast.info).not.toHaveBeenCalled()
    // Act 2: 없어진 인물 — 안내 + 제거
    expect(dropStalePersonFilters([1, 3, 4])).toBe(3)
    // Assert 2
    expect(useSearchStore.getState().filters.personIds).toBeUndefined()
    expect(toast.info).toHaveBeenCalledWith("없어진 인물 조건 3개를 뺐습니다")
    // Act 3: 필터가 없으면 아무 일도 없다
    expect(dropStalePersonFilters([9])).toBe(0)
  })
})
