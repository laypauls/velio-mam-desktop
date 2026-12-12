import { screen, within } from "@testing-library/react"
import type userEvent from "@testing-library/user-event"

/**
 * 상단바 톱니로 설정 화면을 열고(선택: 메뉴 항목 이동) 본문 영역(`main`)을 돌려준다.
 * 라이브러리는 aria-hidden 이라 설정 중에는 `main` 이 하나뿐이다.
 */
export async function openSettingsPage(user: ReturnType<typeof userEvent.setup>, menu?: string): Promise<HTMLElement> {
  await user.click(screen.getByRole("button", { name: "설정" }))
  const nav = await screen.findByRole("navigation", { name: "설정 메뉴" })
  if (menu) await user.click(within(nav).getByRole("button", { name: menu }))
  return screen.getByRole("main")
}

/**
 * `scope` 안의 접힌 「고급 설정」 줄을 모두 펼친다(기본 접힘이라 안의 항목은 펼치기 전에는 DOM 에 없다).
 * `within` 으로 좁힌 요소를 주면 그 섹션만 펼친다. 이미 펼쳐진 줄은 건드리지 않는다.
 */
export async function expandAdvanced(user: ReturnType<typeof userEvent.setup>, scope: HTMLElement): Promise<void> {
  const triggers = within(scope).queryAllByRole("button", { name: /^고급 설정/ })
  for (const trigger of triggers) {
    if (trigger.getAttribute("aria-expanded") === "false") await user.click(trigger)
  }
}
