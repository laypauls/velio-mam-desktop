import { screen, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { createMockApi } from "@/lib/api/mock"
import type { UiApi } from "@/lib/api"
import { renderApp, stubLayout } from "@/test/layout"

/** 라이브러리 그룹 화면 테스트 공통 준비 — mock API 에 그룹을 미리 만들고 앱을 렌더한 뒤 라이브러리 패널이 뜰 때까지 기다린다. */
export const libNav = () => screen.getByRole("navigation", { name: "라이브러리 탐색" })
export const groupsRegion = () => within(libNav()).getByRole("region", { name: "그룹" })

export async function setupGroups(opts: { groups?: [name: string, folderIds: number[]][]; prepare?: (api: UiApi) => void | Promise<void> } = {}) {
  stubLayout()
  const api = createMockApi({ count: 1500, seed: 3 })
  for (const [name, folderIds] of opts.groups ?? []) await api.libraryGroupCreate(name, folderIds)
  await opts.prepare?.(api)
  renderApp(api)
  await within(await screen.findByRole("navigation", { name: "라이브러리 탐색" })).findByRole("region", { name: "라이브러리" })
  return { api, user: userEvent.setup() }
}
