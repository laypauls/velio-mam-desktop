import { useTranslation } from "react-i18next"
import { toast } from "sonner"
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog"
import { useDeleteGroup } from "@/hooks/useLibraryGroups"
import { errorKey } from "@/lib/errors"
import type { LibraryGroup } from "@/lib/ipc-contract-groups"

/**
 * 그룹 삭제 확인 — 그룹만 지우고 폴더·파일은 그대로다(원본과 무관하므로 비밀번호 인증 없음).
 * 보던 그룹이 지워지면 `useViewGuards` 가 "전체" 로 돌린다.
 */
export function GroupDeleteDialog({ group, onClose }: { group: LibraryGroup | null; onClose: () => void }) {
  const { t } = useTranslation()
  const del = useDeleteGroup()
  const confirm = () => {
    if (!group) return
    del.mutate(group.groupId, { onError: (e) => void toast.error(t(errorKey(e))) })
  }
  return (
    <AlertDialog open={group !== null} onOpenChange={(o) => !o && onClose()}>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>{t("libraryGroups.deleteDialog.title")}</AlertDialogTitle>
          <AlertDialogDescription className="break-keep">{t("libraryGroups.deleteDialog.description", { name: group?.name ?? "" })}</AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>{t("common.cancel")}</AlertDialogCancel>
          <AlertDialogAction variant="destructive" disabled={del.isPending} onClick={confirm}>
            {t("libraryGroups.deleteDialog.confirm")}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}
