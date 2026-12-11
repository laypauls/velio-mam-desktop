// Categories: Happy (T-ui-structdlg-01 merge, 03 unmerge, 05 move, 06 exclude, 07 accept, 08 reset) / Validation (02 merge rejection inline) / Boundary (04 picker filters same depth, 09 outside a structure view no items)
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import "@/i18n"
import { StructTreeBody } from "@/components/shell/SidebarStructTrees"
import { useStructTrees } from "@/hooks/useStruct"
import { AssetContextMenu } from "@/components/gallery/AssetContextMenu"
import { ApiProvider } from "@/lib/api"
import { createMockApi } from "@/lib/api/mock"
import { MOCK_STRUCT_PLUGIN } from "@/lib/api/mock-struct"
import type { AssetSummary } from "@/lib/ipc-contract"
import { resetAllStores, useSearchStore } from "@/stores"
import { StructDialogs } from "./StructDialogs"

vi.mock("sonner", () => ({ toast: { error: vi.fn(), success: vi.fn(), info: vi.fn(), warning: vi.fn() } }))
vi.mock("@/lib/ipc-plugin", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/ipc-plugin")>()),
  pluginContributions: vi.fn(() => Promise.resolve({ menuItems: [], exportProviders: [] })),
}))

const P = MOCK_STRUCT_PLUGIN

/** 사이드바 그룹 없이 구성 트리 본문만 그린다 — 노드 메뉴(합치기)는 전역·그룹 트리가 같은 컴포넌트를 쓴다 */
function TreeHarness() {
  const trees = useStructTrees()
  return (
    <>
      {(trees.data ?? []).map((t) => (
        <section key={t.providerId} aria-label={t.title}>
          <StructTreeBody tree={t} />
        </section>
      ))}
    </>
  )
}

function asset(assetId: number): AssetSummary {
  return {
    assetId, fileName: `ep${assetId}.mp4`, mediaType: "video", availability: "online", width: 1, height: 1, durationMs: 1000, fileSize: 1,
    capturedAt: null, modifiedAt: 0, favorite: false, rating: 0, thumbState: "pending", aiState: "none", title: null, revision: 1,
  }
}

function setup(ui: "tree" | "menu", view?: Parameters<ReturnType<typeof useSearchStore.getState>["setView"]>[0]) {
  resetAllStores()
  const api = createMockApi({ count: 1500, seed: 3 })
  if (view) useSearchStore.getState().setView(view)
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  const items = [asset(10), asset(11)]
  render(
    <QueryClientProvider client={client}>
      <ApiProvider api={api}>
        {ui === "tree" ? (
          <TreeHarness />
        ) : (
          <AssetContextMenu lookup={(id) => items.find((a) => a.assetId === id)}>
            {items.map((a) => (
              <div key={a.assetId} data-asset-id={a.assetId}>
                {a.fileName}
              </div>
            ))}
          </AssetContextMenu>
        )}
        <StructDialogs />
      </ApiProvider>
    </QueryClientProvider>,
  )
  return { api, user: userEvent.setup() }
}

const tvTree = async () => within(await screen.findByRole("region", { name: "TV 시리즈" }))

beforeEach(() => resetAllStores())
afterEach(() => vi.restoreAllMocks())

describe("structure merge dialogs", () => {
  it("T-ui-structdlg-01 [Happy] node menu → merge: pick a same-depth target, see the 'from now on' note, confirm → structMergeNode(from, to) and the dialog closes", async () => {
    const { api, user } = setup("tree")
    const merge = vi.spyOn(api, "structMergeNode")
    const tv = await tvTree()
    await user.click(await tv.findByRole("button", { name: "브레이킹 배드 메뉴" }))
    await user.click(await screen.findByRole("menuitem", { name: "다른 노드에 합치기…" }))
    const dialog = await screen.findByRole("dialog", { name: "'브레이킹 배드' 합치기" })
    // 같은 깊이(시리즈)만 — 자기 자신·시즌은 후보가 아니다
    const options = await within(dialog).findAllByRole("radio")
    const names = options.map((o) => o.textContent ?? "")
    expect(names.some((n) => n.startsWith("오징어 게임"))).toBe(true)
    expect(names.some((n) => n.startsWith("브레이킹 배드"))).toBe(false)
    expect(names.some((n) => n.includes("시즌"))).toBe(false)
    expect(within(dialog).getByRole("button", { name: "합치기" })).toBeDisabled()
    // Act
    await user.click(within(dialog).getByRole("radio", { name: /^오징어 게임/ }))
    expect(within(dialog).getByText("앞으로 같은 이름의 파일도 '오징어 게임'로 들어갑니다.")).toBeInTheDocument()
    await user.click(within(dialog).getByRole("button", { name: "합치기" }))
    // Assert
    await waitFor(() => expect(merge).toHaveBeenCalledWith(P, "tv", 1, 5))
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument())
    await waitFor(() => expect(tv.queryByRole("button", { name: /^브레이킹 배드\d/ })).not.toBeInTheDocument())
  })

  it("T-ui-structdlg-02 [Validation] a rejected merge stays in the dialog as an inline alert and can be retried", async () => {
    const { api, user } = setup("tree")
    vi.spyOn(api, "structMergeNode").mockRejectedValueOnce({ code: "invalid_input", message: "depth differs" })
    const tv = await tvTree()
    await user.click(await tv.findByRole("button", { name: "브레이킹 배드 메뉴" }))
    await user.click(await screen.findByRole("menuitem", { name: "다른 노드에 합치기…" }))
    const dialog = await screen.findByRole("dialog")
    await user.click(await within(dialog).findByRole("radio", { name: /^오징어 게임/ }))
    await user.click(within(dialog).getByRole("button", { name: "합치기" }))
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("입력값이 올바르지 않습니다")
    expect(screen.getByRole("dialog")).toBeInTheDocument()
    expect(within(dialog).getByRole("button", { name: "합치기" })).toBeEnabled()
  })

  it("T-ui-structdlg-03 [Happy] a merged node offers 합친 이름 보기 / 분리; the dialog lists the merged names and unmerge calls structUnmergeNode(from)", async () => {
    const { api, user } = setup("tree")
    const unmerge = vi.spyOn(api, "structUnmergeNode")
    const tv = await tvTree()
    // 합치지 않은 노드에는 항목이 없다
    await user.click(await tv.findByRole("button", { name: "나의 아저씨 메뉴" }))
    expect(screen.queryByRole("menuitem", { name: "합친 이름 보기 / 분리" })).not.toBeInTheDocument()
    await user.keyboard("{Escape}")
    // Act
    await user.click(await tv.findByRole("button", { name: "오징어 게임 메뉴" }))
    await user.click(await screen.findByRole("menuitem", { name: "합친 이름 보기 / 분리" }))
    const dialog = await screen.findByRole("dialog", { name: "'오징어 게임'에 합쳐진 이름" })
    const list = await within(dialog).findByRole("list", { name: "합쳐진 이름" })
    expect(within(list).getByText("Squid Game")).toBeInTheDocument()
    await user.click(within(dialog).getByRole("button", { name: "Squid Game 분리" }))
    // Assert
    await waitFor(() => expect(unmerge).toHaveBeenCalledWith(P, "tv", 6))
    expect(await within(dialog).findByText("합쳐진 이름이 없습니다.")).toBeInTheDocument()
  })

  it("T-ui-structdlg-04 [Boundary] the picker searches by name (debounced) and shows an empty message when nothing matches", async () => {
    const { user } = setup("tree")
    const tv = await tvTree()
    await user.click(await tv.findByRole("button", { name: "나의 아저씨 메뉴" }))
    await user.click(await screen.findByRole("menuitem", { name: "다른 노드에 합치기…" }))
    const dialog = await screen.findByRole("dialog")
    await within(dialog).findAllByRole("radio")
    await user.type(within(dialog).getByRole("searchbox", { name: "노드 검색" }), "없는이름zzz")
    expect(await within(dialog).findByText("일치하는 노드가 없습니다.")).toBeInTheDocument()
  })
})

describe("structure asset menu", () => {
  const NODE = { kind: "structNode", pluginId: P, providerId: "tv", node: 2 } as const

  it("T-ui-structdlg-05 [Happy] 다른 시리즈로 이동… opens the move dialog for the selection and moves it to the picked node", async () => {
    const { api, user } = setup("menu", NODE)
    const move = vi.spyOn(api, "structMoveAsset")
    fireEvent.contextMenu(screen.getByText("ep10.mp4"))
    await user.click(await screen.findByRole("menuitem", { name: "다른 시리즈로 이동…" }))
    const dialog = await screen.findByRole("dialog", { name: "다른 시리즈로 이동" })
    expect(within(dialog).getByText("선택한 파일 1개를 이 구성의 다른 노드로 옮깁니다. 플러그인을 다시 실행해도 유지됩니다.")).toBeInTheDocument()
    expect(within(dialog).getByRole("button", { name: "이동" })).toBeDisabled()
    await user.click(await within(dialog).findByRole("radio", { name: /^나의 아저씨/ }))
    await user.click(within(dialog).getByRole("button", { name: "이동" }))
    await waitFor(() => expect(move).toHaveBeenCalledWith(P, "tv", [10], 4, undefined))
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument())
  })

  it("T-ui-structdlg-06 [Happy] 구성에서 제외 sends nodeId null for the targeted asset(s)", async () => {
    const { api, user } = setup("menu", NODE)
    const move = vi.spyOn(api, "structMoveAsset")
    fireEvent.contextMenu(screen.getByText("ep11.mp4"))
    await user.click(await screen.findByRole("menuitem", { name: "구성에서 제외" }))
    await waitFor(() => expect(move).toHaveBeenCalledWith(P, "tv", [11], null, undefined))
  })

  it("T-ui-structdlg-07 [Happy] review assets with a suggestion offer 제안 수락 → structAcceptSuggestion; assets without one don't", async () => {
    const { api, user } = setup("menu", { ...NODE, node: "review" })
    vi.spyOn(api, "structAssetInfo").mockImplementation((_p, _v, ids) =>
      Promise.resolve(ids.map((assetId) => ({ assetId, label: null, overridden: false, suggestion: assetId === 10 ? [{ nodeId: 1, title: "브레이킹 배드" }] : null }))),
    )
    const accept = vi.spyOn(api, "structAcceptSuggestion")
    fireEvent.contextMenu(screen.getByText("ep10.mp4"))
    await user.click(await screen.findByRole("menuitem", { name: "제안 수락" }))
    await waitFor(() => expect(accept).toHaveBeenCalledWith(P, "tv", [10]))
    await act(async () => undefined)
    // 제안 없는 자산
    fireEvent.contextMenu(screen.getByText("ep11.mp4"))
    await screen.findByRole("menuitem", { name: "다른 시리즈로 이동…" })
    expect(screen.queryByRole("menuitem", { name: "제안 수락" })).not.toBeInTheDocument()
  })

  it("T-ui-structdlg-08 [Happy] 원래 분류로 되돌리기 appears only for manually moved assets and sends reset=true", async () => {
    const { api, user } = setup("menu", NODE)
    vi.spyOn(api, "structAssetInfo").mockImplementation((_p, _v, ids) =>
      Promise.resolve(ids.map((assetId) => ({ assetId, label: null, overridden: assetId === 10, suggestion: null }))),
    )
    const move = vi.spyOn(api, "structMoveAsset")
    // 직접 옮기지 않은 자산 — 항목 없음
    fireEvent.contextMenu(screen.getByText("ep11.mp4"))
    await screen.findByRole("menuitem", { name: "구성에서 제외" })
    await waitFor(() => expect(api.structAssetInfo).toHaveBeenCalled())
    expect(screen.queryByRole("menuitem", { name: "원래 분류로 되돌리기" })).not.toBeInTheDocument()
    await user.keyboard("{Escape}")
    // 직접 옮긴 자산
    fireEvent.contextMenu(screen.getByText("ep10.mp4"))
    await user.click(await screen.findByRole("menuitem", { name: "원래 분류로 되돌리기" }))
    await waitFor(() => expect(move).toHaveBeenCalledWith(P, "tv", [10], null, true))
  })

  it("T-ui-structdlg-09 [Boundary] outside a structure view the asset menu has no structure items and nothing is queried", async () => {
    const { api } = setup("menu")
    const info = vi.spyOn(api, "structAssetInfo")
    fireEvent.contextMenu(screen.getByText("ep10.mp4"))
    await screen.findByRole("menu")
    expect(screen.queryByRole("menuitem", { name: "다른 시리즈로 이동…" })).not.toBeInTheDocument()
    expect(info).not.toHaveBeenCalled()
  })
})
