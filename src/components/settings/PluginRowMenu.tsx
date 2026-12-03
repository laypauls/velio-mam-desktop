import { Copy, MoreHorizontal, Undo2 } from "lucide-react"
import { useTranslation } from "react-i18next"
import { Button } from "@/components/ui/button"
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu"
import type { PluginInfo } from "@/lib/ipc-plugin"

/** 기본 제공 플러그인 카드의 ⋯ 메뉴 — 편집용 복사본 만들기(동봉본이 있는 플러그인), 기본 제공본으로 되돌리기(사용자 설치본일 때). 해당 없으면 그리지 않는다. */
export function PluginRowMenu({ plugin, onCopy, onRevert }: { plugin: PluginInfo; onCopy: () => void; onRevert: () => void }) {
  const { t } = useTranslation()
  if (!plugin.bundledAvailable && plugin.origin !== "bundled") return null
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button size="icon-sm" variant="outline" aria-label={t("settings.plugins.menu", { name: plugin.displayName })}>
          <MoreHorizontal aria-hidden="true" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        <DropdownMenuItem onSelect={onCopy}>
          <Copy aria-hidden="true" />
          {t("settings.plugins.copySource")}
        </DropdownMenuItem>
        {plugin.origin === "user" && plugin.bundledAvailable && (
          <DropdownMenuItem onSelect={onRevert}>
            <Undo2 aria-hidden="true" />
            {t("settings.plugins.revertBundled")}
          </DropdownMenuItem>
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  )
}
