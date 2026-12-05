import { ArrowDown, ArrowUp, Boxes, ChevronDown, ChevronRight, FolderOpen, Info, MoreHorizontal, Pencil, Trash2 } from "lucide-react"
import type { ReactNode } from "react"
import { useTranslation } from "react-i18next"
import { Button } from "@/components/ui/button"
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger } from "@/components/ui/dropdown-menu"
import { useGroupScopeNotes } from "@/hooks/useGroupScopeNotes"
import { useFolders } from "@/hooks/useLibrary"
import { useGroupStructTrees } from "@/hooks/useStruct"
import { formatNumber } from "@/lib/format"
import type { LibraryGroup } from "@/lib/ipc-contract-groups"
import { cn } from "@/lib/utils"
import { useSearchStore, useStructUiStore } from "@/stores"
import { StructTreeBody } from "./SidebarStructTrees"

export type GroupEditFocus = "name" | "folders"

export interface GroupTreeActions {
  onEdit: (group: LibraryGroup, focus: GroupEditFocus) => void
  onDelete: (group: LibraryGroup) => void
  /** -1 = 위로, 1 = 아래로 */
  onMove: (group: LibraryGroup, delta: -1 | 1) => void
}

function GroupMenu({ group, first, last, actions }: { group: LibraryGroup; first: boolean; last: boolean; actions: GroupTreeActions }) {
  const { t } = useTranslation()
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button size="icon-xs" variant="ghost" aria-label={t("libraryGroups.menu", { name: group.name })}>
          <MoreHorizontal aria-hidden="true" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start">
        <DropdownMenuItem onSelect={() => actions.onEdit(group, "name")}>
          <Pencil aria-hidden="true" />
          {t("libraryGroups.rename")}
        </DropdownMenuItem>
        <DropdownMenuItem onSelect={() => actions.onEdit(group, "folders")}>
          <FolderOpen aria-hidden="true" />
          {t("libraryGroups.editFolders")}
        </DropdownMenuItem>
        <DropdownMenuItem disabled={first} onSelect={() => actions.onMove(group, -1)}>
          <ArrowUp aria-hidden="true" />
          {t("libraryGroups.moveUp")}
        </DropdownMenuItem>
        <DropdownMenuItem disabled={last} onSelect={() => actions.onMove(group, 1)}>
          <ArrowDown aria-hidden="true" />
          {t("libraryGroups.moveDown")}
        </DropdownMenuItem>
        <DropdownMenuSeparator />
        <DropdownMenuItem variant="destructive" onSelect={() => actions.onDelete(group)}>
          <Trash2 aria-hidden="true" />
          {t("libraryGroups.delete")}
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

function Notice({ children }: { children: ReactNode }) {
  return (
    <div role="note" className="flex flex-col items-start gap-1 px-2 py-1 text-xs text-muted-foreground">
      <p className="flex items-start gap-1.5 break-keep">
        <Info aria-hidden="true" className="mt-0.5 size-3.5 shrink-0" />
        <span>{children}</span>
      </p>
    </div>
  )
}

/**
 * 펼친 그룹의 본문 — 안내(연결 없음·모두 숨김·구성 없음·적용 범위 밖)와 그룹 안 구성 트리.
 * 구성이 1개면 바로, 2개 이상이면 구성 소제목 아래에 노드를 둔다(provider 이름을 하드코딩하지 않는다). 그룹 갤러리는 구성과 무관하게 쓸 수 있다.
 */
function GroupBody({ group, onEditFolders }: { group: LibraryGroup; onEditFolders: () => void }) {
  const { t } = useTranslation()
  const trees = useGroupStructTrees(group.groupId)
  const folders = useFolders().data
  const notes = useGroupScopeNotes(group.folderIds)
  const noFolders = group.folderIds.length === 0
  const allHidden = !noFolders && folders !== undefined && group.folderIds.every((id) => folders.find((f) => f.folderId === id)?.hidden === true)
  // 이 그룹 안에 보일 것이 없는 구성은 그리지 않는다
  const shown = (trees.data ?? []).filter((x) => x.classified + x.review + x.unclassified + x.unprocessed > 0)
  const noStruct = !noFolders && !allHidden && trees.isSuccess && trees.data.length === 0
  return (
    <div className="flex flex-col gap-0.5 pl-6">
      {noFolders && (
        <div className="flex flex-col items-start gap-1">
          <Notice>{t("libraryGroups.noFolders")}</Notice>
          <Button size="xs" variant="outline" className="ml-2" onClick={onEditFolders}>
            <FolderOpen aria-hidden="true" />
            {t("libraryGroups.editFolders")}
          </Button>
        </div>
      )}
      {allHidden && <Notice>{t("libraryGroups.allHidden")}</Notice>}
      {noStruct && <Notice>{t("libraryGroups.noStructHint")}</Notice>}
      {notes.map((n) => (
        <Notice key={n.pluginId}>{t("libraryGroups.outOfScope", { plugin: n.pluginName, count: n.count })}</Notice>
      ))}
      {trees.isPending && <p className="px-3 py-1 text-xs text-muted-foreground">{t("common.loading")}</p>}
      {trees.isError && (
        <p role="alert" className="px-3 py-1 text-xs text-destructive">
          {t("struct.loadError")}
        </p>
      )}
      {shown.length === 1 && <StructTreeBody tree={shown[0]} groupId={group.groupId} />}
      {shown.length >= 2 &&
        shown.map((tree) => (
          <section key={`${tree.pluginId}/${tree.providerId}`} aria-label={tree.title} className="flex flex-col">
            <h3 className="px-2 py-1 text-xs font-medium text-muted-foreground">{tree.title}</h3>
            <StructTreeBody tree={tree} groupId={group.groupId} />
          </section>
        ))}
    </div>
  )
}

/** 사이드바 그룹 한 줄 — 이름 클릭 = 그룹 갤러리, ▾ = 펼치기(그 그룹의 구성 트리는 펼칠 때만 조회), ⋯ = 그룹 메뉴 */
export function GroupTree({ group, first, last, actions }: { group: LibraryGroup; first: boolean; last: boolean; actions: GroupTreeActions }) {
  const { t } = useTranslation()
  const expanded = useStructUiStore((s) => s.expandedGroups[group.groupId] === true)
  const toggle = useStructUiStore((s) => s.toggleGroup)
  const view = useSearchStore((s) => s.view)
  const setView = useSearchStore((s) => s.setView)
  const active = view.kind === "group" && view.groupId === group.groupId
  const Chevron = expanded ? ChevronDown : ChevronRight
  return (
    <li>
      <div className={cn("flex items-center gap-1 rounded-md pr-1 text-sm hover:bg-muted", active && "bg-accent text-accent-foreground")}>
        <button
          type="button"
          aria-label={t(expanded ? "libraryGroups.collapse" : "libraryGroups.expand", { name: group.name })}
          aria-expanded={expanded}
          onClick={() => toggle(group.groupId)}
          className="flex size-6 shrink-0 items-center justify-center rounded-sm"
        >
          <Chevron aria-hidden="true" className="size-4" />
        </button>
        <button
          type="button"
          aria-current={active ? "true" : undefined}
          title={group.name}
          onClick={() => setView({ kind: "group", groupId: group.groupId })}
          className="flex min-w-0 flex-1 items-center gap-1.5 py-1 text-left"
        >
          <Boxes aria-hidden="true" className="size-4 shrink-0 text-muted-foreground" />
          <span className="truncate">{group.name}</span>
          <span className="ml-auto text-xs text-muted-foreground tabular-nums">{formatNumber(group.assetCount)}</span>
        </button>
        <GroupMenu group={group} first={first} last={last} actions={actions} />
      </div>
      {expanded && <GroupBody group={group} onEditFolders={() => actions.onEdit(group, "folders")} />}
    </li>
  )
}
