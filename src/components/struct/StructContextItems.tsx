import { CheckCheck, CircleSlash, FolderInput, RotateCcw } from "lucide-react"
import { useTranslation } from "react-i18next"
import { ContextMenuItem, ContextMenuSeparator } from "@/components/ui/context-menu"
import { useCurrentStruct, useStructAssetInfo } from "@/hooks/useStruct"
import { useStructAcceptSuggestion, useStructMoveAssets, useStructToastError } from "@/hooks/useStructEdits"
import { useSearchStore, useStructUiStore } from "@/stores"

/**
 * 자산 컨텍스트 메뉴의 구성 편집 항목 — 구성 노드 보기에서만 나온다.
 * 다른 시리즈로 이동… / 구성에서 제외 / 원래 분류로 되돌리기(직접 옮긴 자산) / 제안 수락(확인 필요 자산).
 */
export function StructContextItems({ assetId, ids }: { assetId: number; ids: number[] }) {
  const struct = useCurrentStruct()
  if (struct === null) return null
  return <Items struct={struct} assetId={assetId} ids={ids} />
}

function Items({ struct, assetId, ids }: { struct: { pluginId: string; providerId: string }; assetId: number; ids: number[] }) {
  const { t } = useTranslation()
  const info = useStructAssetInfo(struct, assetId)
  const node = useSearchStore((s) => (s.view.kind === "structNode" ? s.view.node : null))
  const openMove = useStructUiStore((s) => s.openMove)
  const moveAssets = useStructMoveAssets()
  const accept = useStructAcceptSuggestion()
  const toastError = useStructToastError()
  // 여러 자산을 골랐을 때는 대상 하나만 보고 판단할 수 없어 되돌리기·수락을 항상 보인다(서버가 해당 없는 자산은 건너뛴다)
  const multi = ids.length > 1
  const showReset = multi || info?.overridden === true
  const showAccept = multi ? node === "review" : info?.suggestion != null
  return (
    <>
      <ContextMenuSeparator />
      {showAccept && (
        <ContextMenuItem onSelect={() => accept.mutate({ ...struct, assetIds: ids }, { onError: toastError })}>
          <CheckCheck aria-hidden="true" />
          {t("struct.menu.accept")}
        </ContextMenuItem>
      )}
      <ContextMenuItem onSelect={() => openMove({ ...struct, assetIds: ids })}>
        <FolderInput aria-hidden="true" />
        {t("struct.menu.move")}
      </ContextMenuItem>
      {node !== "unclassified" && (
        <ContextMenuItem onSelect={() => moveAssets.mutate({ ...struct, assetIds: ids, nodeId: null }, { onError: toastError })}>
          <CircleSlash aria-hidden="true" />
          {t("struct.menu.exclude")}
        </ContextMenuItem>
      )}
      {showReset && (
        <ContextMenuItem onSelect={() => moveAssets.mutate({ ...struct, assetIds: ids, nodeId: null, reset: true }, { onError: toastError })}>
          <RotateCcw aria-hidden="true" />
          {t("struct.menu.reset")}
        </ContextMenuItem>
      )}
    </>
  )
}
