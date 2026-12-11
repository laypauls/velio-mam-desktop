import { useCurrentStruct, useStructAssetInfo } from "@/hooks/useStruct"
import { useTranslation } from "react-i18next"

/**
 * 구성 노드 보기의 카드 보조 표시 — 플러그인이 준 `label`(예: 3화), 확인 필요 자산은 제안 경로("A › B ?").
 * 썸네일 왼쪽 아래(가용성·길이 칩이 있는 맨 아래 줄 바로 위)에 겹친다(카드 높이는 격자 계산이 고정이라 줄을 더하지 않는다). 구성 노드 보기가 아니면 아무것도 그리지 않고 조회도 하지 않는다.
 */
export function StructCardExtra({ assetId }: { assetId: number }) {
  const struct = useCurrentStruct()
  if (struct === null) return null
  return <Chip struct={struct} assetId={assetId} />
}

function Chip({ struct, assetId }: { struct: { pluginId: string; providerId: string }; assetId: number }) {
  const { t } = useTranslation()
  const info = useStructAssetInfo(struct, assetId)
  if (!info) return null
  const suggestion = info.suggestion?.map((p) => p.title).join(" › ")
  const text = suggestion ? t("struct.cardSuggestion", { path: suggestion }) : info.label
  if (!text) return null
  return (
    <span
      data-testid="struct-card-extra"
      title={info.overridden ? `${text} · ${t("struct.cardOverridden")}` : text}
      className="pointer-events-none absolute bottom-8 left-1.5 max-w-[calc(100%-12px)] truncate rounded-sm bg-overlay px-1.5 py-0.5 text-[11px] font-semibold text-overlay-foreground"
    >
      {text}
      {info.overridden && <span className="sr-only"> ({t("struct.cardOverridden")})</span>}
    </span>
  )
}
