import { CircleCheck } from "lucide-react"
import { useState, type MouseEvent } from "react"
import { useTranslation } from "react-i18next"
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
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { useFailedActions, useFailedList } from "@/hooks/useJobDismiss"
import { formatNumber } from "@/lib/format"
import type { FailureListKind } from "@/lib/ipc-contract"
import { useSelectionStore } from "@/stores"
import { FailedListRows } from "./FailedListRows"

interface Props {
  /** 대상 종류. null 이면 닫힌 상태 */
  kind: FailureListKind | null
  onClose: () => void
}

type Confirm = "selected" | "all"

/**
 * 실패 목록 — 원인(고정 코드의 번역 문구)을 확인하고, 선택 다시 시도·선택 삭제·모두 삭제를 한다.
 * 삭제는 MAM 관리 데이터(실패 표시)만 바꾸므로 비밀번호 없이 `AlertDialog` 확인만 거친다.
 */
export function FailedListDialog({ kind, onClose }: Props) {
  const { t } = useTranslation()
  const query = useFailedList(kind)
  const { retry, dismiss } = useFailedActions(kind)
  const selectOnly = useSelectionStore((s) => s.selectOnly)
  const [selected, setSelected] = useState<ReadonlySet<number>>(new Set())
  const [confirm, setConfirm] = useState<Confirm | null>(null)

  const rows = query.data?.pages.flatMap((p) => p.items) ?? []
  const total = query.data?.pages[0]?.total ?? 0
  // 목록이 갱신돼 사라진 행의 선택은 세지 않는다
  const picked = rows.filter((r) => selected.has(r.assetId)).map((r) => r.assetId)
  const busy = retry.isPending || dismiss.isPending
  const name = kind === null ? "" : t(`status.kind.${kind}`)

  const toggle = (id: number) =>
    setSelected((prev) => {
      const next = new Set(prev)
      if (next.has(id)) next.delete(id)
      else next.add(id)
      return next
    })
  const close = () => {
    setSelected(new Set())
    setConfirm(null)
    onClose()
  }
  const openAsset = (id: number) => {
    selectOnly(id)
    close()
  }
  const runDismiss = (e: MouseEvent) => {
    e.preventDefault() // 실패 시 확인 대화상자를 닫지 않는다
    if (busy || confirm === null) return
    dismiss.mutate(confirm === "all" ? null : picked, {
      onSuccess: () => {
        setConfirm(null)
        setSelected(new Set())
      },
    })
  }

  return (
    <>
      <Dialog open={kind !== null} onOpenChange={(open) => !open && !busy && close()}>
        <DialogContent className="sm:max-w-2xl">
          <DialogHeader>
            <DialogTitle className="break-keep">{t("status.detail.failedList.title", { name, count: formatNumber(total) })}</DialogTitle>
            <DialogDescription className="break-keep">{t("status.detail.failedList.description")}</DialogDescription>
          </DialogHeader>
          <div aria-busy={query.isPending || query.isFetching || busy} className="flex min-h-0 flex-col">
            {query.isError ? (
              <p role="alert" className="text-sm break-keep text-destructive">
                {t("status.detail.failedList.loadError")}
              </p>
            ) : kind !== null && !query.isPending && rows.length === 0 ? (
              <div role="status" className="flex flex-col items-center gap-1 py-10 text-center">
                <CircleCheck aria-hidden="true" className="size-8 text-muted-foreground" />
                <p className="font-medium break-keep">{t("status.detail.failedList.emptyTitle")}</p>
                <p className="text-sm break-keep text-muted-foreground">{t("status.detail.failedList.emptyDescription")}</p>
              </div>
            ) : kind !== null && rows.length > 0 ? (
              <FailedListRows
                kind={kind}
                rows={rows}
                selected={selected}
                onToggle={toggle}
                onOpen={openAsset}
                hasNext={query.hasNextPage}
                fetching={query.isFetchingNextPage}
                fetchNext={() => void query.fetchNextPage()}
              />
            ) : (
              <p className="py-10 text-center text-sm text-muted-foreground">{t("common.loading")}</p>
            )}
          </div>
          <DialogFooter className="items-center sm:justify-between">
            <span className="text-sm text-muted-foreground">{t("status.detail.failedList.selected", { count: formatNumber(picked.length) })}</span>
            <div className="flex flex-wrap justify-end gap-2">
              <Button size="sm" variant="outline" disabled={picked.length === 0 || busy} onClick={() => retry.mutate(picked, { onSuccess: () => setSelected(new Set()) })}>
                {t("status.detail.failedList.retrySelected")}
              </Button>
              <Button size="sm" variant="outline" disabled={picked.length === 0 || busy} onClick={() => setConfirm("selected")}>
                {t("status.detail.failedList.dismissSelected")}
              </Button>
              <Button size="sm" variant="destructive" disabled={total === 0 || busy} onClick={() => setConfirm("all")}>
                {t("status.detail.failedList.dismissAll")}
              </Button>
            </div>
          </DialogFooter>
        </DialogContent>
      </Dialog>
      <AlertDialog open={confirm !== null} onOpenChange={(open) => !open && !dismiss.isPending && setConfirm(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle className="break-keep">
              {confirm === "all"
                ? t("status.detail.failedList.dismissTitleAll", { name, count: formatNumber(total) })
                : t("status.detail.failedList.dismissTitleSelected", { count: formatNumber(picked.length) })}
            </AlertDialogTitle>
            <AlertDialogDescription className="break-keep">{t("status.detail.failedList.dismissDescription")}</AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={dismiss.isPending}>{t("common.cancel")}</AlertDialogCancel>
            <AlertDialogAction variant="destructive" disabled={dismiss.isPending} onClick={runDismiss}>
              {t("status.detail.failedList.dismissConfirm")}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  )
}
