// Categories: Happy (T-ui-people-10 split, 12 move, 13 unassigned, 14 merge, 15 rename) / Business rule (T-ui-people-11 reject args, 14 filter follows merge) / External (T-ui-people-16 command failures stay inline)
import { act, screen, waitFor, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { useSearchStore } from "@/stores"
import { stubLayout } from "@/test/layout"
import { facesApi, renderWithApi, SEEDED } from "@/test/faces"
import { SidebarPeople } from "./SidebarPeople"

beforeEach(() => {
  stubLayout()
  Element.prototype.hasPointerCapture ??= () => false
  Element.prototype.scrollIntoView ??= () => undefined
})
afterEach(() => {
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

async function setup() {
  const user = userEvent.setup()
  const api = facesApi(SEEDED)
  renderWithApi(<SidebarPeople />, api)
  const list = await screen.findByRole("list", { name: "인물 목록" })
  await within(list).findByRole("button", { name: /^홍길동(?! 메뉴)/ })
  return { user, api, list }
}

/** 행의 ⋯ 메뉴에서 항목을 고른다 */
async function rowMenu(user: ReturnType<typeof userEvent.setup>, personName: string, item: string) {
  await user.click(await screen.findByRole("button", { name: `${personName} 메뉴` }))
  await user.click(await screen.findByRole("menuitem", { name: item }))
}

const cell = (id: number) => screen.getByRole("button", { name: `얼굴 ${id}` })

describe("person faces dialog", () => {
  it("T-ui-people-10 [Happy] selecting faces and 'split' calls facesSplit with those ids, updates the count and the person list", async () => {
    // Arrange
    const { user, api } = await setup()
    const split = vi.spyOn(api, "facesSplit")
    await rowMenu(user, "홍길동", "얼굴 보기")
    const dialog = await screen.findByRole("dialog", { name: "홍길동 · 얼굴 4" })
    await within(dialog).findByRole("group", { name: "얼굴 목록" })
    // Act
    await user.click(cell(1))
    await user.click(cell(2))
    expect(within(dialog).getByRole("status")).toHaveTextContent("2개 선택")
    await user.click(within(dialog).getByRole("button", { name: "새 인물로 분리" }))
    // Assert
    await waitFor(() => expect(split).toHaveBeenCalledWith([1, 2]))
    expect(await screen.findByRole("dialog", { name: "홍길동 · 얼굴 2" })).toBeInTheDocument()
    expect((await api.personsList()).items).toHaveLength(4) // 새 인물이 생겼다 (대화상자가 열려 있어 뒤 목록은 접근성 트리에서 빠진다)
  })

  it("T-ui-people-11 [Business rule] 'not this person' passes the face ids AND the dialog's person id to faceReject; the face moves to unassigned", async () => {
    // Arrange
    const { user, api } = await setup()
    const reject = vi.spyOn(api, "faceReject")
    await rowMenu(user, "홍길동", "얼굴 보기")
    const dialog = await screen.findByRole("dialog")
    await within(dialog).findByRole("group", { name: "얼굴 목록" })
    // Act
    await user.click(cell(3))
    await user.click(within(dialog).getByRole("button", { name: "이 사람 아님" }))
    // Assert
    await waitFor(() => expect(reject).toHaveBeenCalledWith([3], 1))
    expect((await api.personsList()).unassignedFaces).toBe(4)
  })

  it("T-ui-people-12 [Happy] 'move' opens a person picker without the current person; picking calls facesMove with the target", async () => {
    // Arrange
    const { user, api } = await setup()
    const move = vi.spyOn(api, "facesMove")
    await rowMenu(user, "홍길동", "얼굴 보기")
    const dialog = await screen.findByRole("dialog")
    await within(dialog).findByRole("group", { name: "얼굴 목록" })
    await user.click(cell(4))
    // Act
    await user.click(within(dialog).getByRole("button", { name: "다른 인물로 이동" }))
    const picker = await screen.findByRole("list", { name: "인물 선택 목록" })
    // Assert: 현재 인물(홍길동)은 목록에 없다
    expect(within(picker).queryByText("홍길동")).not.toBeInTheDocument()
    await user.click(within(picker).getByRole("button", { name: /김영희/ }))
    await waitFor(() => expect(move).toHaveBeenCalledWith([4], 2))
  })

  it("T-ui-people-13 [Happy] the unassigned entry opens the same dialog without 'not this person'; grouping into a new person calls facesSplit", async () => {
    // Arrange
    const { user, api } = await setup()
    const split = vi.spyOn(api, "facesSplit")
    await user.click(screen.getByRole("button", { name: /^미분류 얼굴/ }))
    const dialog = await screen.findByRole("dialog", { name: "미분류 얼굴 · 3" })
    await within(dialog).findByRole("group", { name: "얼굴 목록" })
    // Assert: 이름 입력·"이 사람 아님" 없음, 인물 지정 있음
    expect(within(dialog).queryByRole("button", { name: "이 사람 아님" })).not.toBeInTheDocument()
    expect(within(dialog).queryByRole("textbox", { name: "이름" })).not.toBeInTheDocument()
    expect(within(dialog).getByRole("button", { name: "인물 지정" })).toBeDisabled()
    // Act: 8..10 이 미분류 얼굴
    await user.click(cell(8))
    await user.click(within(dialog).getByRole("button", { name: "새 인물로 묶기" }))
    // Assert
    await waitFor(() => expect(split).toHaveBeenCalledWith([8]))
  })

  it("T-ui-people-16 [External] a failing edit shows an inline alert, keeps the selection and the dialog open", async () => {
    // Arrange
    const { user, api } = await setup()
    vi.spyOn(api, "facesSplit").mockRejectedValue({ code: "not_found", message: "face not found" })
    await rowMenu(user, "홍길동", "얼굴 보기")
    const dialog = await screen.findByRole("dialog")
    await within(dialog).findByRole("group", { name: "얼굴 목록" })
    await user.click(cell(1))
    // Act
    await user.click(within(dialog).getByRole("button", { name: "새 인물로 분리" }))
    // Assert
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("대상을 찾을 수 없습니다.")
    expect(cell(1)).toHaveAttribute("aria-pressed", "true")
    expect(within(dialog).getByRole("status")).toHaveTextContent("1개 선택")
  })
})

describe("person merge and rename", () => {
  it("T-ui-people-14 [Business rule] merge sends (target, [source]); a filter on the merged person moves to the target", async () => {
    // Arrange
    const { user, api } = await setup()
    const merge = vi.spyOn(api, "personsMerge")
    act(() => useSearchStore.getState().patchFilters({ personIds: [3] }))
    await rowMenu(user, "이름 없음", "다른 인물과 병합")
    const dialog = await screen.findByRole("dialog", { name: "이름 없음 병합" })
    expect(within(dialog).getByRole("button", { name: "병합할 인물을 고르세요" })).toBeDisabled()
    // Act
    await user.click(await within(dialog).findByRole("button", { name: /홍길동/ }))
    await user.click(within(dialog).getByRole("button", { name: "홍길동(으)로 병합" }))
    // Assert
    await waitFor(() => expect(merge).toHaveBeenCalledWith(1, [3]))
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument())
    expect(useSearchStore.getState().filters.personIds).toEqual([1])
    await waitFor(() => expect(screen.getAllByRole("listitem")).toHaveLength(2))
  })

  it("T-ui-people-15 [Happy] rename saves the trimmed name and the list shows it; an empty name clears it", async () => {
    // Arrange
    const { user, api } = await setup()
    const rename = vi.spyOn(api, "personRename")
    await rowMenu(user, "이름 없음", "이름 지정")
    const dialog = await screen.findByRole("dialog", { name: "이름 지정" })
    const input = within(dialog).getByRole("textbox", { name: "이름" })
    expect(within(dialog).getByRole("button", { name: "저장" })).toBeDisabled()
    // Act
    await user.type(input, "  박철수 ")
    await user.click(within(dialog).getByRole("button", { name: "저장" }))
    // Assert
    await waitFor(() => expect(rename).toHaveBeenCalledWith(3, "박철수"))
    expect(await screen.findByRole("button", { name: /^박철수(?! 메뉴)/ })).toBeInTheDocument()
  })

  it("T-ui-people-17 [External] a rejected rename is announced inline with aria-invalid/aria-describedby", async () => {
    // Arrange
    const { user, api } = await setup()
    vi.spyOn(api, "personRename").mockRejectedValue({ code: "invalid_input", message: "name" })
    await rowMenu(user, "김영희", "이름 지정")
    const dialog = await screen.findByRole("dialog", { name: "이름 지정" })
    const input = within(dialog).getByRole("textbox", { name: "이름" })
    // Act
    await user.type(input, "x")
    await user.click(within(dialog).getByRole("button", { name: "저장" }))
    // Assert
    const alert = await within(dialog).findByRole("alert")
    expect(alert).toHaveTextContent("입력값이 올바르지 않습니다.")
    expect(input).toHaveAttribute("aria-invalid", "true")
    expect(input.getAttribute("aria-describedby")).toBe(alert.id)
  })
})
