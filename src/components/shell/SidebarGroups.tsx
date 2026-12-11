import { Plus } from "lucide-react"
import { useState } from "react"
import { useTranslation } from "react-i18next"
import { toast } from "sonner"
import { GroupDeleteDialog } from "@/components/groups/GroupDeleteDialog"
import { GroupDialog, type GroupDialogState } from "@/components/groups/GroupDialog"
import { Button } from "@/components/ui/button"
import { useLibraryGroups, useReorderGroups } from "@/hooks/useLibraryGroups"
import { errorKey } from "@/lib/errors"
import type { LibraryGroup } from "@/lib/ipc-contract-groups"
import { GroupTree, type GroupTreeActions } from "./GroupTree"

/**
 * 라이브러리 패널의 "그룹" 섹션 — 그룹 이름·자산 수와 그룹 안 구성 트리. 그룹이 0개여도 헤더(+ 만들기)는 보인다.
 * 만들기·편집 Dialog 와 삭제 확인은 여기서 연다(패널이 닫히면 함께 닫힌다).
 */
export function SidebarGroups() {
  const { t } = useTranslation()
  const groups = useLibraryGroups()
  const reorder = useReorderGroups()
  const [dialog, setDialog] = useState<GroupDialogState | null>(null)
  const [deleting, setDeleting] = useState<LibraryGroup | null>(null)
  const list = groups.data ?? []

  const actions: GroupTreeActions = {
    onEdit: (group, focus) => setDialog({ mode: "edit", group, focus }),
    onDelete: setDeleting,
    onMove: (group, delta) => {
      const ids = list.map((g) => g.groupId)
      const from = ids.indexOf(group.groupId)
      const to = from + delta
      if (from < 0 || to < 0 || to >= ids.length) return
      ;[ids[from], ids[to]] = [ids[to], ids[from]]
      reorder.mutate(ids, { onError: (e) => void toast.error(t(errorKey(e))) })
    },
  }

  return (
    <section aria-label={t("libraryGroups.title")} className="flex flex-col border-t border-border pt-1">
      <div className="flex items-center gap-1 pl-1">
        <h3 className="min-w-0 flex-1 truncate px-1 py-1 text-xs font-medium text-muted-foreground">{t("libraryGroups.title")}</h3>
        <Button size="icon-xs" variant="ghost" aria-label={t("libraryGroups.create")} onClick={() => setDialog({ mode: "create" })}>
          <Plus aria-hidden="true" />
        </Button>
      </div>
      {groups.isError && (
        <p role="alert" className="px-3 py-1 text-xs break-keep text-destructive">
          {t("libraryGroups.loadError")}
        </p>
      )}
      <ul>
        {list.map((g, i) => (
          <GroupTree key={g.groupId} group={g} first={i === 0} last={i === list.length - 1} actions={actions} />
        ))}
      </ul>
      <GroupDialog state={dialog} onClose={() => setDialog(null)} />
      <GroupDeleteDialog group={deleting} onClose={() => setDeleting(null)} />
    </section>
  )
}
