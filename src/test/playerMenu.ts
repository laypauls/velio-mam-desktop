import { fireEvent, screen, waitFor, within } from "@testing-library/react"
import { expect } from "vitest"
import type userEvent from "@testing-library/user-event"

type User = ReturnType<typeof userEvent.setup>

/** 컨트롤 바 ⚙ 메뉴(플레이어 설정)를 열고 메뉴 요소를 돌려준다 — 배속 배지가 있으면 이름이 `플레이어 설정 (재생 속도 …)` 로 바뀐다 */
export async function openPlayerMenu(user: User): Promise<HTMLElement> {
  await user.click(screen.getByRole("button", { name: /^플레이어 설정/ }))
  return screen.findByRole("menu")
}

/**
 * 하위 메뉴 안의 항목(라디오·체크)을 고른다 — jsdom 에서는 좌표가 모두 0 이라 Radix 의 하위 메뉴 "포인터 이동 유예 영역" 이 포인터 이동을 가로채 user.click 이 항목에 닿지 않는다.
 * 선택은 항목의 click 이 처리하므로 click 이벤트를 직접 보낸다(실제 포인터 경로는 tauri dev 로 확인).
 */
export function pickSubItem(item: HTMLElement): void {
  fireEvent.click(item)
}

/** ⚙ 메뉴의 하위 메뉴 항목(재생 속도·자막)을 열고 하위 메뉴 요소를 돌려준다 */
export async function openPlayerSubMenu(user: User, menu: HTMLElement, name: string | RegExp): Promise<HTMLElement> {
  await user.click(within(menu).getByRole("menuitem", { name }))
  const menus = await screen.findAllByRole("menu")
  return menus[menus.length - 1]
}

/** ⚙ 메뉴 → 하위 메뉴까지 한 번에 */
export async function openPlayerSub(user: User, name: string | RegExp): Promise<HTMLElement> {
  return openPlayerSubMenu(user, await openPlayerMenu(user), name)
}

/** 열린 ⚙ 메뉴를 Esc 로 닫고 사라질 때까지 기다린다 */
export async function closePlayerMenu(): Promise<void> {
  fireEvent.keyDown(screen.getAllByRole("menu")[0], { key: "Escape" })
  await waitFor(() => expect(screen.queryByRole("menu")).toBeNull())
}

/** ⚙ 메뉴의 "구간만" 체크 항목을 눌러 바꾸고 메뉴를 닫는다 */
export async function toggleRangesOnly(user: User): Promise<void> {
  const menu = await openPlayerMenu(user)
  await user.click(within(menu).getByRole("menuitemcheckbox", { name: "구간만" }))
  await closePlayerMenu()
}

/** ⚙ 메뉴의 "구간만" 체크 상태를 읽고 메뉴를 닫는다 — 항목이 없으면 null */
export async function rangesOnlyChecked(user: User): Promise<boolean | null> {
  const menu = await openPlayerMenu(user)
  const item = within(menu).queryByRole("menuitemcheckbox", { name: "구간만" })
  const checked = item === null ? null : item.getAttribute("aria-checked") === "true"
  await closePlayerMenu()
  return checked
}
