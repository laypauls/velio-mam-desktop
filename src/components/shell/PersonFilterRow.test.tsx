// Categories: Business rule (T-ui-pfilter-01 hidden when OFF, 02 AND multi-select) / Boundary (T-ui-pfilter-03 name search, reset)
import { screen, waitFor, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { useSearchStore } from "@/stores"
import { facesApi, renderWithApi, SEEDED } from "@/test/faces"
import { stubLayout } from "@/test/layout"
import { FilterPopover } from "./FilterPopover"

beforeEach(() => {
  stubLayout()
  Element.prototype.hasPointerCapture ??= () => false
})
afterEach(() => {
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

const personIds = () => useSearchStore.getState().filters.personIds

async function openFilter(api = facesApi(SEEDED)) {
  const user = userEvent.setup()
  renderWithApi(<FilterPopover />, api)
  await user.click(screen.getByRole("button", { name: "필터" }))
  return user
}

describe("person filter in the filter popover", () => {
  it("T-ui-pfilter-01 [Business rule] gate OFF: the 인물 group is not rendered", async () => {
    // Arrange + Act
    const api = facesApi({ persons: [{ name: "홍길동", faces: 1 }] })
    const status = vi.spyOn(api, "facesGetStatus")
    const list = vi.spyOn(api, "personsList")
    await openFilter(api)
    // Assert: 상태 응답을 받은 뒤에도 인물 그룹이 없고, 인물 목록은 요청하지도 않는다
    await waitFor(() => expect(status).toHaveBeenCalled())
    expect(screen.getByText("미디어 유형")).toBeInTheDocument()
    expect(screen.queryByRole("group", { name: "인물" })).not.toBeInTheDocument()
    expect(list).not.toHaveBeenCalled()
  })

  it("T-ui-pfilter-02 [Business rule] gate ON: checking persons builds an AND list; unchecking the last one removes the key; the badge counts it once", async () => {
    // Arrange
    const user = await openFilter()
    const group = await screen.findByRole("group", { name: "인물" })
    const row = (name: string) => within(group).findByRole("checkbox", { name: new RegExp(name) })
    // Act 1
    await user.click(await row("홍길동"))
    await user.click(await row("김영희"))
    // Assert 1
    expect(personIds()).toEqual([1, 2])
    expect(screen.getByLabelText("적용된 필터 1개")).toBeInTheDocument()
    // Act 2
    await user.click(await row("홍길동"))
    await user.click(await row("김영희"))
    // Assert 2
    expect(personIds()).toBeUndefined()
    expect(JSON.stringify(useSearchStore.getState().filters)).not.toContain("personIds")
  })

  it("T-ui-pfilter-03 [Boundary] the name search narrows the list; no match shows a message; reset clears the person filter", async () => {
    // Arrange
    const user = await openFilter()
    const group = await screen.findByRole("group", { name: "인물" })
    await within(group).findByRole("checkbox", { name: /홍길동/ })
    // Act 1
    await user.type(within(group).getByRole("searchbox", { name: "필터에서 인물 찾기" }), "김")
    // Assert 1
    await waitFor(() => expect(within(group).queryByRole("checkbox", { name: /홍길동/ })).not.toBeInTheDocument())
    expect(within(group).getByRole("checkbox", { name: /김영희/ })).toBeInTheDocument()
    // Act 2
    await user.clear(within(group).getByRole("searchbox"))
    await user.type(within(group).getByRole("searchbox"), "없는이름")
    // Assert 2
    expect(await within(group).findByText("일치하는 인물이 없습니다")).toBeInTheDocument()
    // Act 3: 초기화
    useSearchStore.getState().patchFilters({ personIds: [1] })
    await user.click(screen.getByRole("button", { name: "필터 초기화" }))
    // Assert 3
    expect(personIds()).toBeUndefined()
  })
})
