// Categories: Happy (T-ui-dismiss-08) / Boundary (T-ui-dismiss-08b)
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { render, screen, waitFor } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { toast } from "sonner"
import { afterEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { ApiProvider } from "@/lib/api"
import { createMockApi } from "@/lib/api/mock"
import type { AssetDetail } from "@/lib/ipc-contract"
import { StatusBanner } from "./StatusBanner"

vi.mock("sonner", () => ({ toast: { error: vi.fn(), success: vi.fn(), info: vi.fn() } }))

afterEach(() => vi.clearAllMocks())

async function setup(patch: Partial<AssetDetail>) {
  const api = createMockApi({ count: 10 })
  const detail: AssetDetail = { ...(await api.getAssetDetail(1)), ...patch }
  const retry = vi.spyOn(api, "processingRetryAsset").mockResolvedValue({ meta: false, thumb: true, hash: false })
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <ApiProvider api={api}>
        <StatusBanner detail={detail} />
      </ApiProvider>
    </QueryClientProvider>
  )
  return { retry, detail, user: userEvent.setup() }
}

describe("StatusBanner cancelled processing (D9b)", () => {
  it("T-ui-dismiss-08 [Happy] shows the cancelled banner and [다시 처리] calls processingRetryAsset(id)", async () => {
    // Arrange
    const { retry, detail, user } = await setup({ processingCancelled: ["thumb", "hash"] })
    // Assert
    expect(screen.getByText("처리 대기를 삭제했습니다")).toBeTruthy()
    expect(screen.getByText("삭제한 대기 작업: 썸네일, 중복 검사")).toBeTruthy()
    // Act
    await user.click(screen.getByRole("button", { name: "다시 처리" }))
    // Assert
    expect(retry).toHaveBeenCalledWith(detail.assetId)
    await waitFor(() => expect(toast.success).toHaveBeenCalledTimes(1))
  })

  it("T-ui-dismiss-08b [Boundary] no banner when nothing was cancelled; offline assets get no [다시 처리]", async () => {
    await setup({ processingCancelled: [] })
    expect(screen.queryByText("처리 대기를 삭제했습니다")).toBeNull()
  })

  it("T-ui-dismiss-08c [Boundary] an offline asset shows the banner without the retry button", async () => {
    await setup({ processingCancelled: ["meta"], availability: "offline" })
    expect(screen.getByText("처리 대기를 삭제했습니다")).toBeTruthy()
    expect(screen.queryByRole("button", { name: "다시 처리" })).toBeNull()
  })
})
