// Categories: Happy (T-ui-plookup-01 names for a restored search) / Business rule (T-ui-plookup-02 stale id after merge event, 03 empty removes key) / External (T-ui-plookup-04 lookup failure) / Boundary (T-ui-plookup-05 chunking)
import { act, screen, waitFor } from "@testing-library/react"
import { afterEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { useSearchStore } from "@/stores"
import { facesApi, SEEDED } from "@/test/faces"
import { renderApp, stubLayout } from "@/test/layout"

afterEach(() => {
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

const personIds = () => useSearchStore.getState().filters.personIds
const restore = (ids: number[]) => act(() => useSearchStore.getState().patchFilters({ personIds: ids }))

describe("person filter lookup", () => {
  it("T-ui-plookup-01 [Happy] a restored search resolves real names through persons_get", async () => {
    // Arrange
    stubLayout()
    const api = facesApi(SEEDED)
    const get = vi.spyOn(api, "personsGet")
    renderApp(api)
    await screen.findByRole("button", { name: "인물" })
    // Act
    restore([2, 1])
    // Assert
    expect(await screen.findByRole("button", { name: "인물 조건 제거: 김영희" })).toBeInTheDocument()
    expect(screen.getByRole("button", { name: "인물 조건 제거: 홍길동" })).toBeInTheDocument()
    expect(get).toHaveBeenCalledWith([1, 2])
    expect(personIds()).toEqual([2, 1])
  })

  it("T-ui-plookup-02 [Business rule] a merge done elsewhere (changed event) drops the vanished id and keeps the rest", async () => {
    // Arrange
    stubLayout()
    const api = facesApi(SEEDED)
    renderApp(api)
    await screen.findByRole("button", { name: "인물" })
    restore([1, 3])
    await screen.findByRole("button", { name: "인물 조건 제거: 홍길동" })
    // Act: 인물 3 이 1 로 병합됨 (이 화면 밖에서)
    await act(async () => void (await api.personsMerge(1, [3])))
    // Assert
    await waitFor(() => expect(personIds()).toEqual([1]))
  })

  it("T-ui-plookup-03 [Business rule] when every id is unknown the personIds key is removed", async () => {
    // Arrange
    stubLayout()
    renderApp(facesApi(SEEDED))
    await screen.findByRole("button", { name: "인물" })
    // Act
    restore([98, 99])
    // Assert
    await waitFor(() => expect(personIds()).toBeUndefined())
    expect(JSON.stringify(useSearchStore.getState().filters)).not.toContain("personIds")
  })

  it("T-ui-plookup-04 [External] a failing lookup keeps the ids and shows the numbered fallback chip", async () => {
    // Arrange
    stubLayout()
    const api = facesApi(SEEDED)
    const get = vi.spyOn(api, "personsGet").mockRejectedValue({ code: "internal", message: "boom" })
    renderApp(api)
    await screen.findByRole("button", { name: "인물" })
    // Act
    restore([2])
    // Assert
    await waitFor(() => expect(get).toHaveBeenCalled())
    expect(await screen.findByRole("button", { name: "인물 조건 제거: 이름 없음 #2" })).toBeInTheDocument()
    expect(personIds()).toEqual([2])
  })

  it("T-ui-plookup-05 [Boundary] more than 100 ids are looked up in chunks of at most 100", async () => {
    // Arrange
    stubLayout()
    const api = facesApi(SEEDED)
    const get = vi.spyOn(api, "personsGet")
    renderApp(api)
    await screen.findByRole("button", { name: "인물" })
    // Act
    restore(Array.from({ length: 120 }, (_, i) => i + 1))
    // Assert: 서버 상한을 넘지 않고, 있는 인물(1~3)만 남는다
    await waitFor(() => expect(get.mock.calls.length).toBeGreaterThanOrEqual(2))
    expect(get.mock.calls.slice(0, 2).map((c) => c[0].length)).toEqual([100, 20])
    await waitFor(() => expect(personIds()).toEqual([1, 2, 3]))
  })
})
