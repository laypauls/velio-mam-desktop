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
  // 드래그로 연 경우 놓은 노드가 미리 선택돼 있다 — 사용자가 고르면 그 선택이 우선
  const chosen: { nodeId: number; title: string } | null = picked ?? target?.to ?? null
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
            selected={chosen?.nodeId ?? null}
            onSelect={setPicked}
          />
        )}
        {target?.to && <p className="text-sm font-medium break-keep">{t("struct.mergeDialog.target", { target: chosen?.title ?? "" })}</p>}
        {chosen && <p className="text-sm break-keep">{t("struct.mergeDialog.note", { target: chosen.title })}</p>}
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
            disabled={chosen === null || merge.isPending}
            onClick={() =>
              target &&
              chosen &&
              merge.mutate(
                { pluginId: target.pluginId, providerId: target.providerId, fromNodeId: target.nodeId, toNodeId: chosen.nodeId },
                {
                  onSuccess: () => {
                    toast.success(t("struct.toast.merged", { name: target.title, target: chosen.title }))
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
