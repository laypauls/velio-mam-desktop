import { GitMerge, MoreHorizontal, Pencil, Images, Trash2 } from "lucide-react"
import type { MouseEvent } from "react"
import { useTranslation } from "react-i18next"
import { Button } from "@/components/ui/button"
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger } from "@/components/ui/dropdown-menu"
import { formatNumber } from "@/lib/format"
import type { PersonRow } from "@/lib/ipc-contract-faces"
import { cn } from "@/lib/utils"
import { PersonAvatar } from "./PersonAvatar"
import { personName } from "./personName"

interface Props {
  person: PersonRow
  active: boolean
  onPick: (e: MouseEvent<HTMLButtonElement>) => void
  onRename: () => void
  onFaces: () => void
  onMerge: () => void
  onDelete: () => void
}

/** 인물 패널의 한 줄 — 대표 얼굴 + 이름 + 나온 자산 수. 클릭 = 그 인물 필터, ⋯ = 이름 지정·얼굴 보기·병합·삭제 */
export function PersonListItem({ person, active, onPick, onRename, onFaces, onMerge, onDelete }: Props) {
  const { t } = useTranslation()
  const name = personName(t, person.name)
  return (
    <div className="flex h-full items-center gap-0.5">
      <button
        type="button"
        aria-current={active ? "true" : undefined}
        onClick={onPick}
        className={cn("flex min-w-0 flex-1 items-center gap-2 rounded-md px-2 py-1 text-left text-sm hover:bg-muted", active && "bg-accent text-accent-foreground")}
      >
        <PersonAvatar assetId={person.coverAssetId} faceId={person.coverFaceId} />
        <span className="min-w-0 flex-1 truncate">{name}</span>
        <span className="text-xs text-muted-foreground tabular-nums">{formatNumber(person.assetCount)}</span>
      </button>
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button size="icon-xs" variant="ghost" aria-label={t("people.row.menu", { name })}>
            <MoreHorizontal aria-hidden="true" />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="start">
          <DropdownMenuItem onSelect={onRename}>
            <Pencil aria-hidden="true" />
            {t("people.row.rename")}
          </DropdownMenuItem>
          <DropdownMenuItem onSelect={onFaces}>
            <Images aria-hidden="true" />
            {t("people.row.faces")}
          </DropdownMenuItem>
          <DropdownMenuItem onSelect={onMerge}>
            <GitMerge aria-hidden="true" />
            {t("people.row.merge")}
          </DropdownMenuItem>
          <DropdownMenuSeparator />
          <DropdownMenuItem variant="destructive" onSelect={onDelete}>
            <Trash2 aria-hidden="true" />
            {t("people.row.delete")}
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
    </div>
  )
}
