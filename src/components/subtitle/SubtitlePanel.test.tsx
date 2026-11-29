// Categories: Happy (T-ui-subpanel-01 current line, 02 click seeks) / Business rule (T-ui-subpanel-03 follow stops on user scroll) / Boundary (T-ui-subpanel-04 find: cycle, case, NFC, no match; 04b pure helpers) / External (T-ui-subpanel-05 no subtitle, load error)
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { TooltipProvider } from "@/components/ui/tooltip"
import { ApiProvider } from "@/lib/api"
import { createMockApi } from "@/lib/api/mock"
import type { SubtitleSegment } from "@/lib/ipc-contract-ai"
import { resetAllStores, usePlayerClockStore, useViewStore } from "@/stores"
import { stubLayout } from "@/test/layout"
import { aiDetail, SEGMENTS, seedTranscript } from "@/test/generatedSubtitle"
import { SubtitlePanel } from "./SubtitlePanel"
import { defaultSubtitleName, findRanges, findSegmentMatches, stepMatch } from "./subtitleSearch"

beforeEach(() => {
  resetAllStores()
  // jsdom 은 레이아웃이 없다 — 크기·rAF(취소 API 포함)를 스텁해 가상 목록과 시간 계산이 결정적이다
  stubLayout({ width: 400, height: 320 })
})
afterEach(() => {
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
  delete (Element.prototype as { scrollTo?: unknown }).scrollTo
})

const ASSET = 7
const mpvAt = (timeMs: number, playing = false) => act(() => usePlayerClockStore.getState().publish({ assetId: ASSET, kind: "mpv", timeMs, playing, rate: 1 }))

function mount(segments: SubtitleSegment[] | null) {
  const api = createMockApi({ count: 10 })
  seedTranscript(api, segments)
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <ApiProvider api={api}>
        <TooltipProvider>
          <div className="h-80">
            <SubtitlePanel assetId={ASSET} />
          </div>
        </TooltipProvider>
      </ApiProvider>
    </QueryClientProvider>
  )
  return { api, user: userEvent.setup() }
}

const line = (name: RegExp | string) => screen.findByRole("button", { name })

const MANY: SubtitleSegment[] = Array.from({ length: 120 }, (_, i) => ({ startMs: i * 1000, endMs: i * 1000 + 900, text: `문장 ${i}` }))

describe("SubtitlePanel", () => {
  it("T-ui-subpanel-01 [Happy] the line under the player clock is current; gaps between lines highlight nothing (mpv clock and <video> clock)", async () => {
    // Arrange
    mount(SEGMENTS)
    const first = await line(/생성 하나/)
    const second = screen.getByRole("button", { name: /생성 둘/ })
    // Act + Assert: 구간 안
    mpvAt(1500)
    await waitFor(() => expect(first).toHaveAttribute("aria-current", "true"))
    expect(second).not.toHaveAttribute("aria-current")
    // 구간 사이 빈 시간 — 강조 없음
    mpvAt(2500)
    await waitFor(() => expect(first).not.toHaveAttribute("aria-current"))
    expect(second).not.toHaveAttribute("aria-current")
    // 다음 구간 시작 시각(포함)
    mpvAt(3000)
    await waitFor(() => expect(second).toHaveAttribute("aria-current", "true"))
    // <video> 경로 — seeked 이벤트로 한 번 갱신
    const el = document.createElement("video")
    act(() => usePlayerClockStore.getState().publish({ assetId: ASSET, kind: "html", el }))
    el.currentTime = 1.5
    act(() => void el.dispatchEvent(new Event("seeked")))
    await waitFor(() => expect(first).toHaveAttribute("aria-current", "true"))
    // 다른 자산의 시각은 무시
    act(() => usePlayerClockStore.getState().publish({ assetId: 99, kind: "mpv", timeMs: 3000, playing: false, rate: 1 }))
    await waitFor(() => expect(first).not.toHaveAttribute("aria-current"))
    expect(second).not.toHaveAttribute("aria-current")
  })

  it("T-ui-subpanel-02 [Happy] clicking a line seeks the preview to its start", async () => {
    // Arrange
    const { user } = mount(SEGMENTS)
    // Act
    await user.click(await line(/생성 둘/))
    // Assert
    expect(useViewStore.getState().previewId).toBe(ASSET)
    expect(useViewStore.getState().seekMs).toBe(3000)
  })

  it("T-ui-subpanel-03 [Business rule] user scrolling stops following; '현재 위치로' resumes it", async () => {
    // Arrange
    const scrollTo = vi.fn()
    Element.prototype.scrollTo = scrollTo as unknown as typeof Element.prototype.scrollTo
    mount(MANY)
    await line(/문장 0/)
    // Act 1: 재생 중 → 따라가기
    mpvAt(10_000)
    await waitFor(() => expect(scrollTo).toHaveBeenCalled())
    expect(screen.queryByRole("button", { name: "현재 위치로" })).toBeNull()
    // Act 2: 사용자 스크롤
    fireEvent.wheel(screen.getByRole("list", { name: "자막 구간" }))
    const button = await screen.findByRole("button", { name: "현재 위치로" })
    scrollTo.mockClear()
    mpvAt(20_000)
    await act(async () => undefined)
    // Assert: 따라가지 않는다
    expect(scrollTo).not.toHaveBeenCalled()
    // Act 3: 재개
    fireEvent.click(button)
    // Assert
    expect(scrollTo).toHaveBeenCalled()
    expect(screen.queryByRole("button", { name: "현재 위치로" })).toBeNull()
  })

  it("T-ui-subpanel-04 [Boundary] find cycles through matches forward and backward, ignores case, matches NFD text for an NFC query and reports no match", async () => {
    // Arrange
    const { user } = mount([
      { startMs: 0, endMs: 900, text: "Hello World" },
      { startMs: 1000, endMs: 1900, text: "다른 문장" },
      { startMs: 2000, endMs: 2900, text: "hello again" },
      { startMs: 3000, endMs: 3900, text: "한글 문장".normalize("NFD") },
    ])
    const box = await screen.findByRole("searchbox", { name: "자막에서 찾기" })
    const count = screen.getByRole("status", { name: "" })
    // Act + Assert: 대소문자 무시, 2건, Enter 순환
    await user.type(box, "HELLO")
    expect(count).toHaveTextContent("1/2")
    await user.keyboard("{Enter}")
    expect(count).toHaveTextContent("2/2")
    await user.keyboard("{Enter}")
    expect(count).toHaveTextContent("1/2")
    await user.keyboard("{Shift>}{Enter}{/Shift}")
    expect(count).toHaveTextContent("2/2")
    // 강조는 일치 부분만 <mark> 로
    const marks = within(screen.getByRole("list", { name: "자막 구간" })).getAllByText(/hello/i, { selector: "mark" })
    expect(marks.map((m) => m.textContent)).toEqual(["Hello", "hello"])
    // NFC 질의 ↔ NFD 본문
    await user.clear(box)
    await user.type(box, "한글")
    expect(count).toHaveTextContent("1/1")
    // 결과 없음 — 이동 버튼 비활성
    await user.clear(box)
    await user.type(box, "zzz")
    expect(count).toHaveTextContent("결과 없음")
    expect(screen.getByRole("button", { name: "다음 일치" })).toBeDisabled()
  })

  it("T-ui-subpanel-04b [Boundary] pure find helpers: empty query, step wrap, default export name", () => {
    expect(findSegmentMatches(["a", "b"], "  ")).toEqual([])
    expect(findSegmentMatches(["Abc", "x", "abc"], "ABC")).toEqual([0, 2])
    expect(findRanges("abc ABC", "abc")).toEqual([[0, 3], [4, 7]])
    expect(stepMatch(0, 3, -1)).toBe(2)
    expect(stepMatch(2, 3, 1)).toBe(0)
    expect(stepMatch(0, 0, 1)).toBe(-1)
    expect(defaultSubtitleName("2026_회의_03.mp4", "ko", "srt")).toBe("2026_회의_03.ko.srt")
    expect(defaultSubtitleName("noext", null, "vtt")).toBe("noext.vtt")
    expect(defaultSubtitleName("a.b.mov", "en", "vtt")).toBe("a.b.en.vtt")
  })

  it("T-ui-subpanel-05 [External] no subtitle shows the guidance; a load failure shows an alert", async () => {
    // Arrange + Act: 자막 없음
    mount(null)
    // Assert
    expect(await screen.findByText("자막이 없습니다.")).toBeInTheDocument()
  })

  it("T-ui-subpanel-05b [External] a failed load shows an alert instead of lines", async () => {
    // Arrange
    const api = createMockApi({ count: 10 })
    vi.spyOn(api, "getAssetAi").mockRejectedValue({ code: "internal", message: "x" })
    render(
      <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <ApiProvider api={api}>
          <SubtitlePanel assetId={ASSET} />
        </ApiProvider>
      </QueryClientProvider>
    )
    // Assert
    expect(await screen.findByRole("alert")).toBeInTheDocument()
    expect(aiDetail(null).transcript).toBeNull()
  })
})
