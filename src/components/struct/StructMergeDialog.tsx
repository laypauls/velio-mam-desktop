import { Loader2 } from "lucide-react"
import { useState } from "react"
import { useTranslation } from "react-i18next"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { useStructMergeNode } from "@/hooks/useStructEdits"
import { errorKey } from "@/lib/errors"
import type { StructNodeMatch } from "@/lib/ipc-contract-plugin"
import { useStructUiStore } from "@/stores"
import { StructNodePicker } from "./StructNodePicker"

/** 노드를 같은 깊이의 다른 노드에 합친다(V17 재매핑) — 앞으로 같은 이름으로 들어오는 파일도 대상 노드로 간다. */
export function StructMergeDialog() {
  const { t } = useTranslation()
  const target = useStructUiStore((s) => s.merge)
  const close = useStructUiStore((s) => s.closeMerge)
  const merge = useStructMergeNode()
  const [picked, setPicked] = useState<StructNodeMatch | null>(null)
  const done = () => {
    merge.reset()
    setPicked(null)
    close()
  }
  return (
    <Dialog open={target !== null} onOpenChange={(o) => !o && !merge.isPending && done()}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>{t("struct.mergeDialog.title", { name: target?.title ?? "" })}</DialogTitle>
          <DialogDescription className="break-keep">{t("struct.mergeDialog.description")}</DialogDescription>
        </DialogHeader>
        {target && (
          <StructNodePicker
            pluginId={target.pluginId}
            providerId={target.providerId}
            accept={(m) => m.depth === target.depth && m.nodeId !== target.nodeId}
            selected={picked?.nodeId ?? null}
            onSelect={setPicked}
          />
        )}
        {picked && <p className="text-sm break-keep">{t("struct.mergeDialog.note", { target: picked.title })}</p>}
        {merge.isError && (
          <p role="alert" className="text-sm text-destructive break-keep">
            {t(errorKey(merge.error))}
          </p>
        )}
        <DialogFooter>
          <Button variant="outline" disabled={merge.isPending} onClick={done}>
            {t("common.cancel")}
          </Button>
          <Button
            aria-busy={merge.isPending}
            disabled={picked === null || merge.isPending}
            onClick={() =>
              target &&
              picked &&
              merge.mutate(
                { pluginId: target.pluginId, providerId: target.providerId, fromNodeId: target.nodeId, toNodeId: picked.nodeId },
                {
                  onSuccess: () => {
                    toast.success(t("struct.toast.merged", { name: target.title, target: picked.title }))
                    done()
                  },
                },
              )
            }
          >
            {merge.isPending && <Loader2 aria-hidden="true" className="animate-spin" />}
            {t("struct.mergeDialog.confirm")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
