import { UserRound } from "lucide-react"
import { useApi } from "@/lib/api"
import { cn } from "@/lib/utils"

interface Props {
  assetId: number | null
  faceId: number | null
  className?: string
}

/** 인물의 대표 얼굴 조각(작은 정사각 이미지). 조각이 없으면 사람 아이콘. 장식이라 대체 텍스트는 비운다 — 이름은 옆 텍스트가 맡는다 */
export function PersonAvatar({ assetId, faceId, className }: Props) {
  const api = useApi()
  const box = cn("size-8 shrink-0 rounded-md bg-muted object-cover", className)
  if (assetId === null || faceId === null) {
    return (
      <span aria-hidden="true" className={cn(box, "grid place-items-center text-muted-foreground")}>
        <UserRound className="size-4" />
      </span>
    )
  }
  return <img src={api.faceUrl(assetId, faceId)} alt="" loading="lazy" draggable={false} className={box} />
}
