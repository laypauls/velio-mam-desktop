import { useId, useRef, type KeyboardEvent, type ReactNode } from "react"
import { useTranslation } from "react-i18next"
import { cn } from "@/lib/utils"
import type { SettingsSection } from "@/stores"
import { SETTINGS_GROUPS, SETTINGS_MENU, type SettingsMenuItem } from "./settingsMenu"

/** 그룹 한 묶음 — 넓은 창은 작은 회색 헤더(클릭 불가), 좁은 창(아이콘만)은 헤더 대신 위쪽 구분선. 헤더 글자는 스크린리더용으로 남긴다. */
function NavGroup({ labelKey, first, children }: { labelKey: string; first: boolean; children: ReactNode }) {
  const { t } = useTranslation()
  const headerId = useId()
  return (
    <div role="group" aria-labelledby={headerId} className={cn("flex flex-col gap-1", !first && "max-md:mt-1 max-md:border-t max-md:border-border max-md:pt-2 md:mt-3")}>
      <span id={headerId} className="px-2 pb-0.5 text-xs font-medium break-keep text-muted-foreground max-md:sr-only">
        {t(labelKey)}
      </span>
      {children}
    </div>
  )
}

function NavButton({ item, active, onSelect, register }: { item: SettingsMenuItem; active: boolean; onSelect: (id: SettingsSection) => void; register: (id: SettingsSection, el: HTMLButtonElement | null) => void }) {
  const { t } = useTranslation()
  const Icon = item.icon
  return (
    <button
      type="button"
      ref={(el) => register(item.id, el)}
      title={t(item.labelKey)}
      aria-current={active ? "page" : undefined}
      onClick={() => onSelect(item.id)}
      className={cn(
        "flex items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm outline-none focus-visible:ring-2 focus-visible:ring-ring/50",
        active ? "bg-accent font-medium text-accent-foreground" : "text-muted-foreground hover:bg-accent/50 hover:text-foreground"
      )}
    >
      <Icon aria-hidden="true" className="size-4 shrink-0" />
      <span className="min-w-0 truncate max-md:sr-only">{t(item.labelKey)}</span>
    </button>
  )
}

/**
 * 설정 사이드 메뉴 — 그룹 헤더 아래 항목들. 현재 항목은 `aria-current="page"`, 위·아래 화살표로 이동(Home/End 포함) —
 * 이동은 메뉴 항목만 대상이라 그룹 헤더는 건너뛴다. 좁은 창(md 미만)에서는 아이콘만 보이고 라벨은 스크린리더·툴팁(title)으로 남는다.
 */
export function SettingsNav({ active, onSelect }: { active: SettingsSection; onSelect: (id: SettingsSection) => void }) {
  const { t } = useTranslation()
  const refs = useRef(new Map<SettingsSection, HTMLButtonElement>())

  const register = (id: SettingsSection, el: HTMLButtonElement | null) => {
    if (el) refs.current.set(id, el)
    else refs.current.delete(id)
  }

  const onKeyDown = (e: KeyboardEvent<HTMLElement>) => {
    const last = SETTINGS_MENU.length - 1
    const cur = SETTINGS_MENU.findIndex((m) => m.id === active)
    let next: number
    if (e.key === "ArrowDown") next = cur >= last ? 0 : cur + 1
    else if (e.key === "ArrowUp") next = cur <= 0 ? last : cur - 1
    else if (e.key === "Home") next = 0
    else if (e.key === "End") next = last
    else return
    e.preventDefault()
    const id = SETTINGS_MENU[next].id
    onSelect(id)
    refs.current.get(id)?.focus()
  }

  return (
    // relative: 좁은 창의 sr-only(absolute) 라벨이 스크롤 클리핑을 벗어나지 않게 위치 기준을 만든다
    <nav aria-label={t("settings.menuLabel")} onKeyDown={onKeyDown} className="relative flex w-12 shrink-0 flex-col overflow-y-auto border-r border-border p-2 md:w-52">
      {SETTINGS_GROUPS.map((g, i) => (
        <NavGroup key={g.key} labelKey={g.labelKey} first={i === 0}>
          {g.items.map((item) => (
            <NavButton key={item.id} item={item} active={item.id === active} onSelect={onSelect} register={register} />
          ))}
        </NavGroup>
      ))}
    </nav>
  )
}
