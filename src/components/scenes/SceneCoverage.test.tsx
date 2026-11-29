// Categories: Business rule (T-ui-moment-14 bulk subtitle generation asks for confirmation that states its library-wide scope) / Validation (cancel sends nothing)
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { render, screen, waitFor, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { afterEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { ApiProvider } from "@/lib/api"
import { createMockApi } from "@/lib/api/mock"
import { SceneCoverageCard } from "./SceneCoverageCard"

vi.mock("sonner", () => ({ toast: { error: vi.fn(), success: vi.fn(), info: vi.fn(), warning: vi.fn() } }))
vi.mock("@/hooks/useSubtitleActions", () => ({ useSubtitleActions: () => ({ block: null, reasonText: null, generate: vi.fn(), available: true }) }))

afterEach(() => vi.restoreAllMocks())

function mount() {
  const api = createMockApi({ count: 10 })
  const all = vi.spyOn(api, "generateSubtitlesAll").mockResolvedValue({ queued: 3, skipped: 0 })
  render(
    <QueryClientProvider client={new QueryClient()}>
      <ApiProvider api={api}>
        <SceneCoverageCard coverage={{ subtitled: 2, total: 5 }} />
      </ApiProvider>
    </QueryClientProvider>
  )
  return { all, user: userEvent.setup() }
}

describe("SceneCoverageCard", () => {
  it("T-ui-moment-14 [Business rule] the button opens a confirmation saying it targets the whole library; only confirming queues generation, cancelling sends nothing", async () => {
    // Arrange
    const { all, user } = mount()
    expect(screen.getByText(/자막 있음 2 \/ 5개/)).toBeInTheDocument()
    // Act 1: 취소
    await user.click(screen.getByRole("button", { name: "자막 없는 항목 생성" }))
    const dialog = await screen.findByRole("alertdialog")
    // Assert 1
    expect(dialog).toHaveTextContent("라이브러리 전체에서 자막이 없는 동영상·음성")
    await user.click(within(dialog).getByRole("button", { name: "취소" }))
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull())
    expect(all).not.toHaveBeenCalled()
    // Act 2: 확인
    await user.click(screen.getByRole("button", { name: "자막 없는 항목 생성" }))
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "생성 시작" }))
    // Assert 2
    await waitFor(() => expect(all).toHaveBeenCalledTimes(1))
  })
})
