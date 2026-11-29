// Categories: Happy (T-ui-people-30 delete, 34 unnamed title) / Business rule (T-ui-people-32 filter chip removed) / Validation (T-ui-people-31 cancel) / External (T-ui-people-33 failure)
import { act, screen, waitFor, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { toast } from "sonner"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { useSearchStore } from "@/stores"
import { stubLayout } from "@/test/layout"
import { facesApi, renderWithApi, SEEDED } from "@/test/faces"
import { SidebarPeople } from "./SidebarPeople"

vi.mock("sonner", () => ({ toast: { error: vi.fn(), success: vi.fn(), info: vi.fn(), warning: vi.fn() } }))

beforeEach(() => {
  stubLayout()
  vi.mocked(toast.error).mockClear()
  vi.mocked(toast.success).mockClear()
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
  return { user, api }
}

async function openDelete(user: ReturnType<typeof userEvent.setup>, personName: string) {
  await user.click(await screen.findByRole("button", { name: `${personName} 메뉴` }))
  await user.click(await screen.findByRole("menuitem", { name: "삭제" }))
  return screen.findByRole("alertdialog")
}

describe("person delete", () => {
  it("T-ui-people-30 [Happy] menu -> confirm calls personDelete once with the id, toasts, and the person leaves the list", async () => {
    // Arrange
    const { user, api } = await setup()
    const del = vi.spyOn(api, "personDelete")
    // Act
    const dialog = await openDelete(user, "김영희")
    expect(within(dialog).getByText('"김영희"을 삭제할까요?')).toBeInTheDocument()
    expect(dialog).toHaveTextContent("얼굴 2개는 미분류로 돌아가며")
    await user.click(within(dialog).getByRole("button", { name: "삭제" }))
    // Assert
    await waitFor(() => expect(del).toHaveBeenCalledTimes(1))
    expect(del).toHaveBeenCalledWith(2)
    expect(toast.success).toHaveBeenCalledWith("인물을 삭제했습니다")
    await waitFor(() => expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument())
    await waitFor(() => expect(screen.queryByRole("button", { name: /^김영희/ })).not.toBeInTheDocument())
    expect((await api.personsList()).unassignedFaces).toBe(5) // 얼굴 2개가 미분류로
  })

  it("T-ui-people-31 [Validation] cancel closes the dialog without calling personDelete", async () => {
    // Arrange
    const { user, api } = await setup()
    const del = vi.spyOn(api, "personDelete")
    // Act
    const dialog = await openDelete(user, "김영희")
    await user.click(within(dialog).getByRole("button", { name: "취소" }))
    // Assert
    await waitFor(() => expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument())
    expect(del).not.toHaveBeenCalled()
    expect(screen.getByRole("button", { name: /^김영희(?! 메뉴)/ })).toBeInTheDocument()
  })

  it("T-ui-people-32 [Business rule] deleting a person that is in the active person filter removes it from the filter", async () => {
    // Arrange
    const { user } = await setup()
    act(() => useSearchStore.getState().patchFilters({ personIds: [2, 1] }))
    // Act
    const dialog = await openDelete(user, "김영희")
    await user.click(within(dialog).getByRole("button", { name: "삭제" }))
    // Assert
    await waitFor(() => expect(useSearchStore.getState().filters.personIds).toEqual([1]))
  })

  it("T-ui-people-33 [External] a failing delete shows an error toast, keeps the dialog open and the person in the list", async () => {
    // Arrange
    const { user, api } = await setup()
    vi.spyOn(api, "personDelete").mockRejectedValue({ code: "not_found", message: "person not found" })
    act(() => useSearchStore.getState().patchFilters({ personIds: [2] }))
    // Act
    const dialog = await openDelete(user, "김영희")
    await user.click(within(dialog).getByRole("button", { name: "삭제" }))
    // Assert
    await waitFor(() => expect(toast.error).toHaveBeenCalledWith("대상을 찾을 수 없습니다."))
    expect(screen.getByRole("alertdialog")).toBeInTheDocument()
    expect(within(screen.getByRole("alertdialog")).getByRole("button", { name: "삭제" })).toBeEnabled()
    expect(toast.success).not.toHaveBeenCalled()
    expect(useSearchStore.getState().filters.personIds).toEqual([2])
  })

  it("T-ui-people-34 [Boundary] an unnamed person gets the generic title", async () => {
    // Arrange
    const { user } = await setup()
    // Act
    const dialog = await openDelete(user, "이름 없음")
    // Assert
    expect(within(dialog).getByText("이 인물을 삭제할까요?")).toBeInTheDocument()
  })
})
