// Categories: Happy (T-ui-subdel-01 confirm) / Business rule (T-ui-subdel-02 cancel, 03 busy) / External (T-ui-subdel-04 failure)
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { render, screen, waitFor, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { toast } from "sonner"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { TooltipProvider } from "@/components/ui/tooltip"
import { qk } from "@/hooks/keys"
import { ApiProvider } from "@/lib/api"
import { createMockApi } from "@/lib/api/mock"
import type { Subtitle } from "@/lib/ipc-contract-ai"
import { resetAllStores } from "@/stores"
import { SubtitleSection } from "./SubtitleSection"

vi.mock("sonner", () => ({ toast: { error: vi.fn(), success: vi.fn(), info: vi.fn(), warning: vi.fn() } }))

beforeEach(() => resetAllStores())
afterEach(() => {
  vi.restoreAllMocks()
  vi.clearAllMocks()
})

const subtitle: Subtitle = {
  language: "ko",
  text: "안녕하세요",
  engine: "whisper",
  createdAt: 0,
  segments: [{ startMs: 0, endMs: 1000, text: "안녕하세요" }],
}

function setup(busy = false) {
  const api = createMockApi({ count: 10, ai: { consent: true } })
  const del = vi.spyOn(api, "deleteSubtitle").mockResolvedValue({ deleted: true })
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  const invalidate = vi.spyOn(qc, "invalidateQueries")
  render(
    <QueryClientProvider client={qc}>
      <ApiProvider api={api}>
        <TooltipProvider>
          <SubtitleSection assetId={7} subtitle={subtitle} busy={busy} />
        </TooltipProvider>
      </ApiProvider>
    </QueryClientProvider>
  )
  return { del, invalidate, user: userEvent.setup() }
}

describe("SubtitleDeleteButton", () => {
  it("T-ui-subdel-01 [Happy] confirm deletes this asset's subtitle, invalidates the AI/scene queries and shows a success toast", async () => {
    // Arrange
    const { del, invalidate, user } = setup()
    await user.click(screen.getByRole("button", { name: "삭제" }))
    const dialog = await screen.findByRole("alertdialog", { name: "자막을 삭제할까요?" })
    expect(dialog).toHaveTextContent("1개 구간")
    expect(del).not.toHaveBeenCalled()
    // Act
    await user.click(within(dialog).getByRole("button", { name: "삭제" }))
    // Assert
    await waitFor(() => expect(del).toHaveBeenCalledWith(7))
    await waitFor(() => expect(toast.success).toHaveBeenCalledWith("자막을 삭제했습니다."))
    const keys = invalidate.mock.calls.map((c) => c[0]?.queryKey)
    for (const k of [qk.assetAi(7), qk.analysisHistory(7), qk.momentsAll, qk.momentCoverageAll, qk.search]) expect(keys).toContainEqual(k)
  })

  it("T-ui-subdel-02 [Business rule] cancelling the confirmation deletes nothing", async () => {
    // Arrange
    const { del, user } = setup()
    await user.click(screen.getByRole("button", { name: "삭제" }))
    await screen.findByRole("alertdialog")
    // Act
    await user.click(screen.getByRole("button", { name: "취소" }))
    // Assert
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull())
    expect(del).not.toHaveBeenCalled()
  })

  it("T-ui-subdel-03 [Business rule] while the subtitle step is queued/running the delete button is disabled", () => {
    // Arrange / Act
    const { del } = setup(true)
    // Assert
    expect(screen.getByRole("button", { name: "삭제" })).toBeDisabled()
    expect(del).not.toHaveBeenCalled()
  })

  it("T-ui-subdel-04 [External] a rejected delete shows an error toast and keeps the subtitle on screen", async () => {
    // Arrange
    const { del, user } = setup()
    del.mockRejectedValue({ code: "ai_busy", message: "busy" })
    await user.click(screen.getByRole("button", { name: "삭제" }))
    const dialog = await screen.findByRole("alertdialog")
    // Act
    await user.click(within(dialog).getByRole("button", { name: "삭제" }))
    // Assert
    await waitFor(() => expect(toast.error).toHaveBeenCalledWith(expect.stringContaining("AI 분석")))
    expect(toast.success).not.toHaveBeenCalled()
    expect(screen.getByRole("list", { name: "자막 구간" })).toBeInTheDocument()
  })
})
