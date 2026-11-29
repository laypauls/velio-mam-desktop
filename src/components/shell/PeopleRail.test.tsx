// Categories: Business rule (T-ui-people-01 gate OFF, 02 gate ON, 06 gate off drops filter) / Happy (T-ui-people-03 pick, 04 remove chip) / Boundary (T-ui-people-05 saved search JSON, 07 ctrl-click AND, 08 unknown name chip)
import { act, screen, waitFor, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { afterEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { createMockApi } from "@/lib/api/mock"
import { useSearchStore, useViewStore } from "@/stores"
import { openSidebarSection, renderApp, stubLayout } from "@/test/layout"
import { facesApi, SEEDED } from "@/test/faces"

afterEach(() => {
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

const nav = () => screen.getByRole("navigation", { name: "라이브러리 탐색" })
const personIds = () => useSearchStore.getState().filters.personIds
/** 인물 행의 선택 버튼 — ⋯ 메뉴 버튼("이름 메뉴")과 구분한다 */
const person = (name: string) => new RegExp(`^${name}(?! 메뉴)`)

describe("people rail section", () => {
  it("T-ui-people-01 [Business rule] gate OFF: no rail button, a saved people section falls back to the library and is corrected", async () => {
    // Arrange
    stubLayout()
    renderApp(createMockApi({ count: 50 }))
    await within(await screen.findByRole("navigation", { name: "라이브러리 탐색" })).findByRole("region", { name: "라이브러리" })
    // Act: 저장값이 "people" 인 상태를 흉내
    openSidebarSection("people")
    // Assert
    expect(screen.queryByRole("button", { name: "인물" })).not.toBeInTheDocument()
    expect(within(nav()).getByRole("region", { name: "라이브러리" })).toBeInTheDocument()
    await waitFor(() => expect(useViewStore.getState().sidebarTab).toBe("library"))
  })

  it("T-ui-people-02 [Business rule] gate ON: the rail shows the 인물 button and its panel lists persons by asset count with the unassigned entry", async () => {
    // Arrange
    stubLayout()
    const user = userEvent.setup()
    renderApp(facesApi(SEEDED))
    // Act
    await user.click(await screen.findByRole("button", { name: "인물" }))
    // Assert
    const region = await within(nav()).findByRole("region", { name: "인물" })
    const list = await within(region).findByRole("list", { name: "인물 목록" })
    const names = within(list).getAllByRole("listitem").map((li) => li.textContent)
    expect(names[0]).toContain("홍길동")
    expect(names[1]).toContain("김영희")
    expect(names[2]).toContain("이름 없음")
    expect(within(region).getByRole("button", { name: /^미분류 얼굴/ })).toHaveTextContent("3")
  })

  it("T-ui-people-03 [Happy] clicking a person filters the gallery by that person and shows a removable chip; removing it clears the filter", async () => {
    // Arrange
    stubLayout()
    const user = userEvent.setup()
    renderApp(facesApi(SEEDED), { section: "people" })
    const list = await screen.findByRole("list", { name: "인물 목록" })
    // Act 1: 선택
    await user.click(within(list).getByRole("button", { name: person("홍길동") }))
    // Assert 1
    expect(personIds()).toEqual([1])
    const chips = screen.getByRole("list", { name: "선택한 인물" })
    expect(within(chips).getByText("홍길동")).toBeInTheDocument()
    expect(within(list).getByRole("button", { name: person("홍길동") })).toHaveAttribute("aria-current", "true")
    // Act 2: 칩 제거
    await user.click(screen.getByRole("button", { name: "인물 조건 제거: 홍길동" }))
    // Assert 2: 빈 목록이 아니라 키 자체가 없다
    expect(personIds()).toBeUndefined()
    expect(screen.queryByRole("list", { name: "선택한 인물" })).not.toBeInTheDocument()
  })

  it("T-ui-people-05 [Boundary] the recorded search JSON has no personIds when empty and carries ids when picked", async () => {
    // Arrange
    stubLayout()
    const user = userEvent.setup()
    const api = facesApi(SEEDED)
    const record = vi.spyOn(api, "recordRecentSearch")
    renderApp(api, { section: "people" })
    const list = await screen.findByRole("list", { name: "인물 목록" })
    const box = screen.getByRole("combobox", { name: "검색" })
    // Act 1: 인물 없이 검색
    await user.type(box, "여행{Enter}")
    // Assert 1
    await waitFor(() => expect(record).toHaveBeenCalledTimes(1))
    expect(JSON.stringify(record.mock.calls[0][1])).not.toContain("personIds")
    // Act 2: 인물을 고르고 다시 검색
    await user.click(within(list).getByRole("button", { name: person("김영희") }))
    await user.clear(box)
    await user.type(box, "바다{Enter}")
    // Assert 2
    await waitFor(() => expect(record).toHaveBeenCalledTimes(2))
    expect(JSON.stringify(record.mock.calls[1][1])).toContain('"personIds":[2]')
  })

  it("T-ui-people-07 [Business rule] Ctrl+click adds a second person (AND); clicking a selected person again removes only that one", async () => {
    // Arrange
    stubLayout()
    const user = userEvent.setup()
    renderApp(facesApi(SEEDED), { section: "people" })
    const list = await screen.findByRole("list", { name: "인물 목록" })
    await user.click(within(list).getByRole("button", { name: person("홍길동") }))
    // Act 1
    await user.keyboard("{Control>}")
    await user.click(within(list).getByRole("button", { name: person("김영희") }))
    await user.keyboard("{/Control}")
    // Assert 1
    expect(personIds()).toEqual([1, 2])
    // Act 2: 일반 클릭은 같은 인물이면 해제
    await user.click(within(list).getByRole("button", { name: person("홍길동") }))
    // Assert 2
    expect(personIds()).toEqual([2])
  })

  it("T-ui-people-08 [Boundary] a person id restored without a known name shows a numbered placeholder chip that can still be removed", async () => {
    // Arrange: 저장된 검색 등으로 이름을 모르는 id 가 필터에 들어온 상태
    stubLayout()
    const user = userEvent.setup()
    renderApp(facesApi({ ...SEEDED, persons: [] }))
    await screen.findByRole("button", { name: "인물" })
    // Act
    act(() => useSearchStore.getState().patchFilters({ personIds: [99] }))
    // Assert
    const chip = await screen.findByText("이름 없음 #99")
    expect(chip).toBeInTheDocument()
    await user.click(screen.getByRole("button", { name: "인물 조건 제거: 이름 없음 #99" }))
    expect(personIds()).toBeUndefined()
  })

  it("T-ui-people-06 [Business rule] turning faces off drops the person filter and hides the rail button", async () => {
    // Arrange
    stubLayout()
    const api = facesApi(SEEDED)
    renderApp(api)
    await screen.findByRole("button", { name: "인물" })
    act(() => useSearchStore.getState().patchFilters({ personIds: [1] }))
    // Act: 끄기(데이터 유지) — 변경 이벤트가 상태를 다시 읽게 한다
    await act(async () => void (await api.facesSetEnabled(false)))
    // Assert
    await waitFor(() => expect(screen.queryByRole("button", { name: "인물" })).not.toBeInTheDocument())
    await waitFor(() => expect(personIds()).toBeUndefined())
  })
})
