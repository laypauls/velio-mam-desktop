// Categories: Business rule (T-ui-pchips-01 gate OFF / no faces) / Happy (T-ui-pchips-03 filter) / Business rule (T-ui-pchips-04 video asset: no seek button) / Boundary (T-ui-pchips-05 grouping, 06 overflow)
import { screen, waitFor, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { afterEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { useSearchStore } from "@/stores"
import { facesApi, renderWithApi, SEEDED } from "@/test/faces"
import { PersonChips, groupFaces } from "./PersonChips"

afterEach(() => vi.restoreAllMocks())

describe("detail person chips", () => {
  it("T-ui-pchips-01 [Business rule] gate OFF renders nothing and never queries faces; gate ON without faces on this asset renders nothing", async () => {
    // Arrange
    const off = facesApi({ persons: [{ name: "홍길동", faces: 1, assetIds: [1] }] })
    const status = vi.spyOn(off, "facesGetStatus")
    const spyOff = vi.spyOn(off, "assetFaces")
    const { unmount } = renderWithApi(<PersonChips assetId={1} />, off)
    // Act + Assert 1
    await waitFor(() => expect(status).toHaveBeenCalled())
    expect(spyOff).not.toHaveBeenCalled()
    expect(screen.queryByRole("region", { name: "인물" })).not.toBeInTheDocument()
    unmount()
    // Act + Assert 2: 켜져 있지만 이 자산(40)에는 얼굴이 없다
    const on = facesApi(SEEDED)
    const spyOn = vi.spyOn(on, "assetFaces")
    renderWithApi(<PersonChips assetId={40} />, on)
    await waitFor(() => expect(spyOn).toHaveBeenCalledWith(40))
    expect(screen.queryByRole("region", { name: "인물" })).not.toBeInTheDocument()
  })

  it("T-ui-pchips-03 [Happy] gate ON: one chip per person; clicking filters by that person only and images have no seek button", async () => {
    // Arrange
    const user = userEvent.setup()
    renderWithApi(<PersonChips assetId={1} />, facesApi(SEEDED))
    const region = await screen.findByRole("region", { name: "인물" })
    // Act
    await user.click(within(region).getByRole("button", { name: "홍길동 인물로 보기" }))
    // Assert
    expect(useSearchStore.getState().filters.personIds).toEqual([1])
    expect(within(region).queryByRole("button", { name: /부터 재생/ })).not.toBeInTheDocument()
  })

  it("T-ui-pchips-04 [Business rule] faces on a video asset still show person chips but never a time/seek button (images only)", async () => {
    // Arrange
    const api = facesApi({ enabled: true, noticeAccepted: true, persons: [{ name: "홍길동", faces: 1, assetIds: [5] }] })
    renderWithApi(<PersonChips assetId={5} />, api)
    // Act
    const region = await screen.findByRole("region", { name: "인물" })
    // Assert
    expect(within(region).getByRole("button", { name: "홍길동 인물로 보기" })).toBeInTheDocument()
    expect(within(region).getAllByRole("button")).toHaveLength(1)
    expect(within(region).queryByRole("button", { name: /부터 재생/ })).not.toBeInTheDocument()
  })

  it("T-ui-pchips-05 [Boundary] groups by person and counts unassigned faces", () => {
    // Arrange
    const face = (faceId: number, personId: number | null) => ({
      faceId,
      assetId: 1,
      frameMs: null,
      bbox: [0, 0, 1, 1] as [number, number, number, number],
      personId,
      assign: "auto" as const,
      quality: 1,
      personName: personId === null ? null : `p${personId}`,
    })
    // Act
    const { groups, unassigned } = groupFaces([face(1, 1), face(2, 1), face(3, 2), face(4, null)])
    // Assert
    expect(groups.map((g) => [g.personId, g.face.faceId])).toEqual([
      [1, 1],
      [2, 3],
    ])
    expect(unassigned).toBe(1)
  })

  it("T-ui-pchips-06 [Boundary] more than six people show a +N overflow", async () => {
    // Arrange
    const persons = Array.from({ length: 8 }, (_, i) => ({ name: `인물${i + 1}`, faces: 1, assetIds: [9] }))
    renderWithApi(<PersonChips assetId={9} />, facesApi({ enabled: true, noticeAccepted: true, persons }))
    // Assert
    const region = await screen.findByRole("region", { name: "인물" })
    expect(within(region).getAllByRole("button")).toHaveLength(6)
    expect(within(region).getByText("+2")).toBeInTheDocument()
  })
})
