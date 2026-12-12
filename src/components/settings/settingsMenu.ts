import { Brain, Clapperboard, Database, FolderOpen, Info, Lock, MonitorCog, Puzzle, Settings, SlidersHorizontal, Sparkles, type LucideIcon } from "lucide-react"
import type { ComponentType } from "react"
import type { Settings as SettingsData } from "@/lib/ipc-contract"
import type { SettingsSection } from "@/stores"
import { AboutTab } from "./AboutTab"
import { AiLocalTab } from "./AiLocalTab"
import { AiTab } from "./AiTab"
import { DataBackupTab } from "./DataBackupTab"
import { FoldersTab } from "./FoldersTab"
import { GeneralTab } from "./GeneralTab"
import { MetadataFieldsTab } from "./MetadataFieldsTab"
import { PlayerSection } from "./PlayerSection"
import { PluginsTab } from "./PluginsTab"
import { ProtectionTab } from "./ProtectionTab"
import { ViewBehaviorSection } from "./ViewBehaviorSection"

/** 메뉴 그룹 — 번역 키는 `settings.group.<key>` */
export type SettingsGroupKey = "app" | "viewPlay" | "library" | "ai" | "security"

export interface SettingsMenuItem {
  id: SettingsSection
  /** 소속 그룹 — 같은 그룹의 항목은 `SETTINGS_MENU` 에서 연달아 놓는다 */
  group: SettingsGroupKey
  /** 메뉴 라벨·페이지 제목 번역 키. 페이지 설명은 `settings.page.<id>` (id 가 하이픈이어도 그대로 키) */
  labelKey: string
  icon: LucideIcon
  /** 페이지 본문 — 저장된 설정을 받는다(필요 없는 페이지는 무시) */
  page: ComponentType<{ settings: SettingsData }>
}

/** 설정 메뉴 정의 한 곳 — 새 페이지 추가 = 항목 1개 + 컴포넌트 1개 + `SettingsSection` 값/번역 키. 배열 순서 = 메뉴 순서(그룹별로 연속). */
export const SETTINGS_MENU: readonly SettingsMenuItem[] = [
  { id: "general", group: "app", labelKey: "settings.tab.general", icon: Settings, page: GeneralTab },
  { id: "about", group: "app", labelKey: "settings.tab.about", icon: Info, page: AboutTab },
  { id: "view", group: "viewPlay", labelKey: "settings.tab.view", icon: MonitorCog, page: ViewBehaviorSection },
  { id: "player", group: "viewPlay", labelKey: "settings.tab.player", icon: Clapperboard, page: PlayerSection },
  { id: "folders", group: "library", labelKey: "settings.tab.folders", icon: FolderOpen, page: FoldersTab },
  { id: "metadata", group: "library", labelKey: "settings.tab.metadata", icon: SlidersHorizontal, page: MetadataFieldsTab },
  { id: "plugins", group: "library", labelKey: "settings.tab.plugins", icon: Puzzle, page: PluginsTab },
  { id: "ai-local", group: "ai", labelKey: "settings.tab.aiLocal", icon: Brain, page: AiLocalTab },
  { id: "ai", group: "ai", labelKey: "settings.tab.ai", icon: Sparkles, page: AiTab },
  { id: "protection", group: "security", labelKey: "settings.tab.protection", icon: Lock, page: ProtectionTab },
  { id: "data", group: "security", labelKey: "settings.tab.data", icon: Database, page: DataBackupTab },
]

/** 사이드 메뉴의 그룹 헤더 + 항목 — `SETTINGS_MENU` 순서에서 파생한다. */
export const SETTINGS_GROUPS: readonly { key: SettingsGroupKey; labelKey: string; items: SettingsMenuItem[] }[] = SETTINGS_MENU.reduce<
  { key: SettingsGroupKey; labelKey: string; items: SettingsMenuItem[] }[]
>((groups, item) => {
  const last = groups[groups.length - 1]
  if (last?.key === item.group) last.items.push(item)
  else groups.push({ key: item.group, labelKey: `settings.group.${item.group}`, items: [item] })
  return groups
}, [])
