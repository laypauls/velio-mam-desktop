import { Loader2 } from "lucide-react"
import { useState } from "react"
import { useTranslation } from "react-i18next"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { useStructMoveAssets } from "@/hooks/useStructEdits"
import { errorKey } from "@/lib/errors"
import { formatNumber } from "@/lib/format"
import { useStructUiStore } from "@/stores"
import { StructNodePicker } from "./StructNodePicker"

/** 자산을 이 구성의 다른 노드로 옮긴다("다른 시리즈로 이동…") — 플러그인을 다시 실행해도 유지되는 사용자 수정이다. */
export function StructMoveDialog() {
  const { t } = useTranslation()
  const target = useStructUiStore((s) => s.move)
  const close = useStructUiStore((s) => s.closeMove)
  const move = useStructMoveAssets()
  const [picked, setPicked] = useState<number | null>(null)
  const done = () => {
    move.reset()
    setPicked(null)
    close()
  }
  return (
    <Dialog open={target !== null} onOpenChange={(o) => !o && !move.isPending && done()}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>{t("struct.move.title")}</DialogTitle>
          <DialogDescription className="break-keep">{t("struct.move.description", { count: formatNumber(target?.assetIds.length ?? 0) })}</DialogDescription>
        </DialogHeader>
        {target && <StructNodePicker pluginId={target.pluginId} providerId={target.providerId} selected={picked} onSelect={(m) => setPicked(m.nodeId)} />}
        {move.isError && (
          <p role="alert" className="text-sm text-destructive break-keep">
            {t(errorKey(move.error))}
          </p>
        )}
        <DialogFooter>
          <Button variant="outline" disabled={move.isPending} onClick={done}>
            {t("common.cancel")}
          </Button>
          <Button
            aria-busy={move.isPending}
            disabled={picked === null || move.isPending}
            onClick={() => target && picked !== null && move.mutate({ pluginId: target.pluginId, providerId: target.providerId, assetIds: target.assetIds, nodeId: picked }, { onSuccess: done })}
          >
            {move.isPending && <Loader2 aria-hidden="true" className="animate-spin" />}
            {t("struct.move.confirm")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
