// Categories: Validation (T-ui-libgrp-07 inline errors, server mapping) / Happy (T-ui-libgrp-08 hidden badge, edit prefill, update args) / Boundary (08b no-op)
import { screen, waitFor, within } from "@testing-library/react"
import { afterEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { groupsRegion, setupGroups } from "@/test/libraryGroups"

vi.mock("@/lib/ipc-plugin", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/ipc-plugin")>()),
  pluginList: vi.fn(() => Promise.resolve([])),
  onPluginChanged: vi.fn(() => Promise.resolve(() => undefined)),
  onStructChanged: vi.fn(() => Promise.resolve(() => undefined)),
  pluginContributions: vi.fn(() => Promise.resolve({ menuItems: [], exportProviders: [] })),
}))

afterEach(() => {
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

const openCreate = async (user: Awaited<ReturnType<typeof setupGroups>>["user"]) => {
  await user.click(within(groupsRegion()).getByRole("button", { name: "그룹 만들기" }))
  return await screen.findByRole("dialog", { name: "그룹 만들기" })
}

describe("group dialog", () => {
  it("T-ui-libgrp-07 [Validation] empty, too long and duplicate names show an inline error wired with aria-invalid/aria-describedby and never call the API", async () => {
    // Arrange
    const { api, user } = await setupGroups({ groups: [["TV", [2]]] })
    const create = vi.spyOn(api, "libraryGroupCreate")
    const dialog = await openCreate(user)
    const input = within(dialog).getByRole("textbox", { name: "이름" })
    expect(input).not.toHaveAttribute("aria-invalid", "true")
    // Act 1: 빈 이름
    await user.click(within(dialog).getByRole("button", { name: "만들기" }))
    // Assert 1
    const error = await within(dialog).findByText("이름을 입력하세요.")
    expect(input).toHaveAttribute("aria-invalid", "true")
    expect(input).toHaveAttribute("aria-describedby", error.id)
    // Act 2: 입력하면 오류가 사라진다, 65자
    await user.type(input, "가".repeat(65))
    expect(input).not.toHaveAttribute("aria-invalid", "true")
    await user.click(within(dialog).getByRole("button", { name: "만들기" }))
    expect(await within(dialog).findByText("이름은 64자 이하로 입력하세요.")).toBeInTheDocument()
    // Act 3: 대소문자만 다른 중복
    await user.clear(input)
    await user.type(input, "tv")
    await user.click(within(dialog).getByRole("button", { name: "만들기" }))
    expect(await within(dialog).findByText("같은 이름의 그룹이 있습니다.")).toBeInTheDocument()
    expect(input).toHaveAttribute("aria-invalid", "true")
    expect(create).not.toHaveBeenCalled()
  })

  it("T-ui-libgrp-07b [Validation] server already_registered maps to the name field and invalid_input(folderIds) to the folder list, keeping the dialog open", async () => {
    // Arrange
    const { api, user } = await setupGroups()
    const create = vi.spyOn(api, "libraryGroupCreate")
    const dialog = await openCreate(user)
    const input = within(dialog).getByRole("textbox", { name: "이름" })
    await user.type(input, "영화")
    await within(dialog).findByRole("checkbox", { name: /^Videos/ })
    // Act 1: 서버가 같은 이름이라고 답한다
    create.mockRejectedValueOnce({ code: "already_registered", message: "name" })
    await user.click(within(dialog).getByRole("button", { name: "만들기" }))
    // Assert 1
    expect(await within(dialog).findByText("같은 이름의 그룹이 있습니다.")).toBeInTheDocument()
    expect(input).toHaveAttribute("aria-invalid", "true")
    // Act 2: 폴더가 사라졌다고 답한다
    create.mockRejectedValueOnce({ code: "invalid_input", message: "folderIds" })
    await user.type(input, "2")
    await user.click(within(dialog).getByRole("button", { name: "만들기" }))
    // Assert 2
    const folderError = await within(dialog).findByText(/사라진 폴더가 있습니다/)
    expect(within(dialog).getByRole("group", { name: "연결할 관리 폴더" })).toHaveAttribute("aria-describedby", folderError.id)
    expect(screen.getByRole("dialog", { name: "그룹 만들기" })).toBeInTheDocument()
  })

  it("T-ui-libgrp-07c [Happy] creating with chosen folders sends the trimmed name and sorted folder ids, then closes and lists the group", async () => {
    // Arrange
    const { api, user } = await setupGroups()
    const create = vi.spyOn(api, "libraryGroupCreate")
    const dialog = await openCreate(user)
    // Act
    await user.type(within(dialog).getByRole("textbox", { name: "이름" }), "  새 그룹 ")
    await user.click(await within(dialog).findByRole("checkbox", { name: /^Videos/ }))
    await user.click(within(dialog).getByRole("checkbox", { name: /^Photos/ }))
    await user.click(within(dialog).getByRole("button", { name: "만들기" }))
    // Assert
    await waitFor(() => expect(create).toHaveBeenCalledWith("새 그룹", [1, 2]))
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "그룹 만들기" })).not.toBeInTheDocument())
    expect(await within(groupsRegion()).findByRole("button", { name: /^새 그룹\d/ })).toBeInTheDocument()
  })

  it("T-ui-libgrp-08 [Happy] edit pre-checks the linked folders, marks hidden folders with a badge, and sends only the changed fields", async () => {
    // Arrange: 폴더 3 은 숨김, 그룹 = 폴더 2·3
    const { api, user } = await setupGroups({ groups: [["TV", [2, 3]]], prepare: (a) => a.setFolderHidden(3, true).then(() => undefined) })
    const update = vi.spyOn(api, "libraryGroupUpdate")
    // Act
    await user.click(await within(groupsRegion()).findByRole("button", { name: "TV 메뉴" }))
    await user.click(await screen.findByRole("menuitem", { name: "폴더 연결 편집" }))
    const dialog = await screen.findByRole("dialog", { name: "그룹 편집" })
    // Assert: 초기 체크 + 숨김 배지(폴더 3 에만)
    expect(await within(dialog).findByRole("checkbox", { name: /^Videos/ })).toBeChecked()
    expect(within(dialog).getByRole("checkbox", { name: /NAS.Archive/ })).toBeChecked()
    expect(within(dialog).getByRole("checkbox", { name: /^Photos/ })).not.toBeChecked()
    expect(within(dialog).getAllByText("숨김")).toHaveLength(1)
    expect(within(dialog).getByRole("checkbox", { name: /NAS.Archive.*숨김/ })).toBeInTheDocument()
    expect(within(dialog).getByRole("textbox", { name: "이름" })).toHaveValue("TV")
    // Act: 폴더 1 추가 후 저장
    await user.click(within(dialog).getByRole("checkbox", { name: /^Photos/ }))
    await user.click(within(dialog).getByRole("button", { name: "저장" }))
    // Assert: 이름은 그대로이므로 patch 에 없다
    await waitFor(() => expect(update).toHaveBeenCalledWith(1, { folderIds: [1, 2, 3] }))
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "그룹 편집" })).not.toBeInTheDocument())
  })

  it("T-ui-libgrp-08b [Boundary] saving an unchanged edit closes without calling update; renaming sends only the name", async () => {
    // Arrange
    const { api, user } = await setupGroups({ groups: [["TV", [2]]] })
    const update = vi.spyOn(api, "libraryGroupUpdate")
    // Act 1: 변경 없이 저장
    await user.click(await within(groupsRegion()).findByRole("button", { name: "TV 메뉴" }))
    await user.click(await screen.findByRole("menuitem", { name: "이름 바꾸기" }))
    let dialog = await screen.findByRole("dialog", { name: "그룹 편집" })
    expect(within(dialog).getByRole("textbox", { name: "이름" })).toHaveFocus()
    await user.click(await within(dialog).findByRole("button", { name: "저장" }))
    // Assert 1
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "그룹 편집" })).not.toBeInTheDocument())
    expect(update).not.toHaveBeenCalled()
    // Act 2: 이름만 변경
    await user.click(within(groupsRegion()).getByRole("button", { name: "TV 메뉴" }))
    await user.click(await screen.findByRole("menuitem", { name: "이름 바꾸기" }))
    dialog = await screen.findByRole("dialog", { name: "그룹 편집" })
    const input = within(dialog).getByRole("textbox", { name: "이름" })
    await user.clear(input)
    await user.type(input, "드라마")
    await user.click(within(dialog).getByRole("button", { name: "저장" }))
    // Assert 2
    await waitFor(() => expect(update).toHaveBeenCalledWith(1, { name: "드라마" }))
  })

  it("T-ui-libgrp-08c [Boundary] with no managed folders the dialog shows an empty state", async () => {
    // Arrange
    const { api, user } = await setupGroups()
    vi.spyOn(api, "listFolders").mockResolvedValue([])
    // Act
    const dialog = await openCreate(user)
    // Assert
    expect(await within(dialog).findByText("관리 폴더가 없습니다.")).toBeInTheDocument()
  })
})
