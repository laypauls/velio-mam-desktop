import { Undo2 } from "lucide-react"
import { useTranslation } from "react-i18next"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { useStructMerges } from "@/hooks/useStruct"
import { useStructUnmergeNode } from "@/hooks/useStructEdits"
import { errorKey } from "@/lib/errors"
import { useStructUiStore } from "@/stores"

/** 이 노드에 합쳐진 이름 목록 — 항목마다 "분리" 로 합치기를 되돌린다. */
export function StructMergesDialog() {
  const { t } = useTranslation()
  const target = useStructUiStore((s) => s.merges)
  const close = useStructUiStore((s) => s.closeMerges)
  const merges = useStructMerges(target?.pluginId ?? "", target?.providerId ?? "", target?.nodeId ?? 0, target !== null)
  const unmerge = useStructUnmergeNode()
  const done = () => {
    unmerge.reset()
    close()
  }
  const items = merges.data ?? []
  return (
    <Dialog open={target !== null} onOpenChange={(o) => !o && done()}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>{t("struct.merges.title", { name: target?.title ?? "" })}</DialogTitle>
          <DialogDescription className="break-keep">{t("struct.merges.description")}</DialogDescription>
        </DialogHeader>
        {merges.isError ? (
          <p role="alert" className="text-sm text-destructive">
            {t(errorKey(merges.error))}
          </p>
        ) : merges.isPending ? (
          <p role="status" aria-busy="true" className="text-sm text-muted-foreground">
            {t("common.loading")}
          </p>
        ) : items.length === 0 ? (
          <p className="text-sm text-muted-foreground">{t("struct.merges.empty")}</p>
        ) : (
          <ul aria-label={t("struct.merges.list")} className="flex flex-col gap-1">
            {items.map((m) => (
              <li key={m.nodeId} className="flex items-center gap-2 rounded-md border border-border px-3 py-1.5 text-sm">
                <span className="min-w-0 flex-1 truncate">{m.title}</span>
                <Button
                  size="xs"
                  variant="outline"
                  disabled={unmerge.isPending}
                  aria-label={t("struct.merges.unmergeLabel", { name: m.title })}
                  onClick={() =>
                    target &&
                    unmerge.mutate(
                      { pluginId: target.pluginId, providerId: target.providerId, fromNodeId: m.nodeId },
                      { onSuccess: () => toast.success(t("struct.toast.unmerged", { name: m.title })) },
                    )
                  }
                >
                  <Undo2 aria-hidden="true" />
                  {t("struct.merges.unmerge")}
                </Button>
              </li>
            ))}
          </ul>
        )}
        {unmerge.isError && (
          <p role="alert" className="text-sm text-destructive break-keep">
            {t(errorKey(unmerge.error))}
          </p>
        )}
        <DialogFooter>
          <Button variant="outline" onClick={done}>
            {t("common.close")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
