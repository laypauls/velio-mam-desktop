// Categories: Happy (T-ui-tmdb-12 search → select → save) / Boundary (12b no auto search, 12c empty result) / External (T-ui-tmdb-13 inline errors) / Business rule (12d count note, nothing saved on cancel)
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { render, screen, waitFor, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import i18n from "@/i18n"
import * as tmdb from "@/lib/ipc-tmdb"
import { nodeMeta } from "@/test/tmdb"
import { TmdbLinkDialog } from "./TmdbLinkDialog"

vi.mock("@/lib/ipc-tmdb", () => ({ tmdbSearch: vi.fn(), tmdbSetLink: vi.fn() }))

/** P = 노드 소유자(연결 저장), E = 보강 플러그인(검색의 동의·키 주체) — T-ui-enrich-05 */
const P = "app.velio.series-mapper"
const E = "app.velio.tmdb"
const items = [
  { tmdbId: 70523, mediaType: "tv" as const, title: "비밀의 숲", originalTitle: "Stranger", year: 2017, originCountry: ["KR"] },
  { tmdbId: 99, mediaType: "movie" as const, title: "Forest", originalTitle: "Forest", year: null, originCountry: [] },
]

function setup(onClose = vi.fn()) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  render(
    <QueryClientProvider client={client}>
      <TmdbLinkDialog open onClose={onClose} pluginId={P} tmdbPluginId={E} providerId="tv" nodeId={5} nodeTitle="비밀의 숲" count={16} />
    </QueryClientProvider>,
  )
  return { user: userEvent.setup(), onClose }
}

beforeEach(async () => {
  // Radix RadioGroup 이 ResizeObserver 를 쓴다 — jsdom 에 없어 아무것도 하지 않는 스텁을 둔다
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} })
  await i18n.changeLanguage("ko")
  vi.mocked(tmdb.tmdbSearch).mockResolvedValue({ items })
  vi.mocked(tmdb.tmdbSetLink).mockResolvedValue(nodeMeta({ nodeId: 5 }))
})
afterEach(() => {
  vi.clearAllMocks()
  vi.unstubAllGlobals()
})

describe("tmdb link dialog", () => {
  it("T-ui-tmdb-12 [Happy] search (enrichment plugin id) shows text-only candidates; picking one shows the episode count note and saves a user link (node owner id), then closes — T-ui-enrich-05", async () => {
    // Arrange
    const { user, onClose } = setup()
    const dialog = await screen.findByRole("dialog", { name: "비밀의 숲 — 연결 변경" })
    // Act
    await user.click(within(dialog).getByRole("button", { name: "검색" }))
    // Assert: 종류 라디오는 없고, 후보는 텍스트만(이미지 없음) + 종류 배지, 원제가 같으면 생략
    expect(within(dialog).queryByRole("radiogroup", { name: "종류" })).not.toBeInTheDocument()
    const list = await within(dialog).findByRole("radiogroup", { name: "검색 결과" })
    expect(within(list).getByRole("radio", { name: /비밀의 숲 \(2017\) · Stranger · KR$/ })).toHaveAccessibleName("TV 비밀의 숲 (2017) · Stranger · KR")
    expect(within(list).getByRole("radio", { name: /Forest$/ })).toHaveAccessibleName("영화 Forest")
    expect(within(list).getAllByText("TV")).toHaveLength(1)
    expect(within(list).getAllByText("영화")).toHaveLength(1)
    expect(dialog.querySelector("img")).toBeNull()
    expect(tmdb.tmdbSearch).toHaveBeenCalledWith(E, "비밀의 숲")
    // 선택 전에는 저장 불가
    expect(within(dialog).getByRole("button", { name: "연결" })).toBeDisabled()
    // Act: 선택
    await user.click(within(list).getByRole("radio", { name: /비밀의 숲 \(2017\)/ }))
    // Assert
    expect(within(dialog).getByText("이 노드의 회차 16개가 선택한 작품으로 연결됩니다")).toBeInTheDocument()
    await user.click(within(dialog).getByRole("button", { name: "연결" }))
    await waitFor(() => expect(tmdb.tmdbSetLink).toHaveBeenCalledWith(P, "tv", 5, { mediaType: "tv", tmdbId: 70523 }))
    await waitFor(() => expect(onClose).toHaveBeenCalled())
  })

  it("T-ui-tmdb-12e [Business rule] the saved link carries the picked result's own media type (a movie result is saved as movie)", async () => {
    // Arrange
    const { user } = setup()
    const dialog = await screen.findByRole("dialog")
    await user.click(within(dialog).getByRole("button", { name: "검색" }))
    // Act
    await user.click(await within(dialog).findByRole("radio", { name: /Forest$/ }))
    await user.click(within(dialog).getByRole("button", { name: "연결" }))
    // Assert
    await waitFor(() => expect(tmdb.tmdbSetLink).toHaveBeenCalledWith(P, "tv", 5, { mediaType: "movie", tmdbId: 99 }))
  })

  it("T-ui-tmdb-12b [Boundary] typing never searches by itself; an empty query cannot be searched; Enter submits like the button", async () => {
    // Arrange
    const { user } = setup()
    const dialog = await screen.findByRole("dialog")
    const input = within(dialog).getByRole("textbox", { name: "검색어" })
    // Act
    await user.clear(input)
    await user.type(input, "숲")
    // Assert: 입력만으로는 호출 없음
    expect(tmdb.tmdbSearch).not.toHaveBeenCalled()
    await user.clear(input)
    expect(within(dialog).getByRole("button", { name: "검색" })).toBeDisabled()
    // Act: Enter
    await user.type(input, "숲{Enter}")
    // Assert
    await waitFor(() => expect(tmdb.tmdbSearch).toHaveBeenCalledWith(E, "숲"))
  })

  it("T-ui-tmdb-12c [Boundary] an empty result says so and offers nothing to pick", async () => {
    // Arrange
    vi.mocked(tmdb.tmdbSearch).mockResolvedValue({ items: [] })
    const { user } = setup()
    const dialog = await screen.findByRole("dialog")
    // Act
    await user.click(within(dialog).getByRole("button", { name: "검색" }))
    // Assert
    expect(await within(dialog).findByText("검색 결과가 없습니다")).toBeInTheDocument()
    expect(within(dialog).queryByRole("radiogroup", { name: "검색 결과" })).not.toBeInTheDocument()
  })

  it("T-ui-tmdb-12d [Business rule] cancel saves nothing and closes", async () => {
    // Arrange
    const { user, onClose } = setup()
    const dialog = await screen.findByRole("dialog")
    // Act
    await user.click(within(dialog).getByRole("button", { name: "취소" }))
    // Assert
    expect(onClose).toHaveBeenCalled()
    expect(tmdb.tmdbSetLink).not.toHaveBeenCalled()
  })

  it.each([
    ["meta_consent_required", "TMDB 로 정보를 보내는 데 대한 동의가 없습니다"],
    ["meta_config", "TMDB API 키가 없거나 올바르지 않습니다"],
    ["offline", "TMDB 에 연결할 수 없습니다"],
    ["provider_error", "TMDB 서비스에서 오류가 발생했습니다"],
    ["invalid_input", "입력값이 올바르지 않습니다"],
  ])("T-ui-tmdb-13 [External] search error %s is an inline alert in the dialog (no toast, dialog stays open)", async (code, text) => {
    // Arrange
    vi.mocked(tmdb.tmdbSearch).mockRejectedValue({ code, message: "x" })
    const { user, onClose } = setup()
    const dialog = await screen.findByRole("dialog")
    // Act
    await user.click(within(dialog).getByRole("button", { name: "검색" }))
    // Assert
    const alert = await within(dialog).findByRole("alert")
    expect(alert).toHaveTextContent(text)
    expect(onClose).not.toHaveBeenCalled()
  })

  it("T-ui-tmdb-13b [External] a save failure is an inline alert, keeps the selection and the dialog open", async () => {
    // Arrange
    vi.mocked(tmdb.tmdbSetLink).mockRejectedValue({ code: "not_found", message: "x" })
    const { user, onClose } = setup()
    const dialog = await screen.findByRole("dialog")
    await user.click(within(dialog).getByRole("button", { name: "검색" }))
    await user.click(await within(dialog).findByRole("radio", { name: /Forest$/ }))
    // Act
    await user.click(within(dialog).getByRole("button", { name: "연결" }))
    // Assert
    expect(await within(dialog).findByRole("alert")).toBeInTheDocument()
    expect(onClose).not.toHaveBeenCalled()
    expect(within(dialog).getByRole("radio", { name: /Forest$/ })).toBeChecked()
  })
})
