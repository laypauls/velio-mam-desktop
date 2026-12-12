import { FolderPlus, Heart, Star } from "lucide-react"
import { useMemo } from "react"
import { useTranslation } from "react-i18next"
import { CollectionCheckItems, DROPDOWN_MENU_PRIMITIVES } from "@/components/collections/CollectionCheckItems"
import { RatingInput } from "@/components/rating/RatingInput"
import { Button } from "@/components/ui/button"
import { DropdownMenu, DropdownMenuContent, DropdownMenuTrigger } from "@/components/ui/dropdown-menu"
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover"
import { useSetFavorite, useSetRating, useToastError } from "@/hooks/useUserData"
import type { AssetDetail } from "@/lib/ipc-contract"
import { cn } from "@/lib/utils"

/**
 * 보기 머리글의 별점·즐겨찾기·컬렉션 버튼 — 별점은 현재 값을 보여 주는 버튼 1개 + 팝오버(같은 별을 다시 누르면 해제),
 * 즐겨찾기는 하트 토글, 컬렉션은 체크 메뉴(클릭해도 열려 있음). 자산 상세가 없으면 아무것도 그리지 않는다.
 * 열린 팝오버·메뉴 안의 키 입력은 `OPEN_LAYER` 덕분에 플레이어·보기 단축키로 새지 않는다.
 */
export function AssetMarkButtons({ asset }: { asset: AssetDetail | undefined }) {
  if (!asset) return null
  return (
    <div className="flex shrink-0 items-center gap-0.5">
      <RatingMark assetId={asset.assetId} rating={asset.rating} />
      <FavoriteMark assetId={asset.assetId} favorite={asset.favorite} />
      <CollectionMark assetId={asset.assetId} />
    </div>
  )
}

function RatingMark({ assetId, rating }: { assetId: number; rating: number }) {
  const { t } = useTranslation()
  const setRating = useSetRating()
  const toastError = useToastError()
  return (
    <Popover>
      <PopoverTrigger asChild>
        <Button type="button" variant="ghost" size="sm" className="gap-1 px-1.5 tabular-nums" aria-label={t("rating.label")} title={t("rating.label")}>
          <Star aria-hidden="true" className={cn(rating > 0 ? "fill-rating text-rating" : "text-muted-foreground")} />
          {rating > 0 && <span>{rating}</span>}
        </Button>
      </PopoverTrigger>
      <PopoverContent align="end" className="w-auto p-2">
        <RatingInput value={rating} disabled={setRating.isPending} onChange={(v) => setRating.mutate({ assetIds: [assetId], rating: v }, { onError: toastError })} />
      </PopoverContent>
    </Popover>
  )
}

function FavoriteMark({ assetId, favorite }: { assetId: number; favorite: boolean }) {
  const { t } = useTranslation()
  const setFavorite = useSetFavorite()
  const toastError = useToastError()
  return (
    <Button
      type="button"
      variant="ghost"
      size="icon-sm"
      aria-label={t("selection.action.favorite")}
      title={t(favorite ? "favorite.off" : "favorite.on")}
      aria-pressed={favorite}
      disabled={setFavorite.isPending}
      onClick={() => setFavorite.mutate({ assetIds: [assetId], favorite: !favorite }, { onError: toastError })}
    >
      <Heart aria-hidden="true" className={favorite ? "fill-current text-favorite" : undefined} />
    </Button>
  )
}

function CollectionMark({ assetId }: { assetId: number }) {
  const { t } = useTranslation()
  const ids = useMemo(() => [assetId], [assetId])
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button type="button" variant="ghost" size="icon-sm" aria-label={t("context.addToCollection")} title={t("context.addToCollection")}>
          <FolderPlus aria-hidden="true" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-56">
        <CollectionCheckItems ids={ids} primitives={DROPDOWN_MENU_PRIMITIVES} />
      </DropdownMenuContent>
    </DropdownMenu>
  )
}
