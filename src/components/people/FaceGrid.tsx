import { useVirtualizer } from "@tanstack/react-virtual"
import { Check } from "lucide-react"
import { useRef } from "react"
import { useTranslation } from "react-i18next"
import { Skeleton } from "@/components/ui/skeleton"
import { usePersonFaces } from "@/hooks/useFaces"
import { useFetchNearEnd } from "@/hooks/useFetchNearEnd"
import { useApi } from "@/lib/api"
import type { FaceRow } from "@/lib/ipc-contract-faces"
import { cn } from "@/lib/utils"

const COLS = 6
const ROW_PX = 92
const OVERSCAN = 4

interface Props {
  personId: number | null
  selected: ReadonlySet<number>
  onToggle: (faceId: number) => void
}

function FaceCell({ face, selected, onToggle }: { face: FaceRow; selected: boolean; onToggle: () => void }) {
  const { t } = useTranslation()
  const api = useApi()
  return (
    <button
      type="button"
      aria-pressed={selected}
      aria-label={t("people.faces.cell", { id: face.faceId })}
      onClick={onToggle}
      className={cn(
        "relative size-20 overflow-hidden rounded-md bg-muted focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none",
        selected && "ring-2 ring-primary"
      )}
    >
      <img src={api.faceUrl(face.assetId, face.faceId)} alt="" loading="lazy" draggable={false} className="size-full object-cover" />
      {selected && (
        <span aria-hidden="true" className="absolute top-0.5 left-0.5 grid size-5 place-items-center rounded-sm bg-primary text-primary-foreground">
          <Check className="size-3.5" />
        </span>
      )}
    </button>
  )
}

/** 인물(또는 미분류)의 얼굴 격자 — 가상 스크롤 + 페이지 단위 조회. 얼굴 조각은 화면에 보이는 행만 그린다 */
export function FaceGrid({ personId, selected, onToggle }: Props) {
  const { t } = useTranslation()
  const q = usePersonFaces(personId)
  const faces = q.data?.pages.flatMap((p) => p.items) ?? []
  const rows = Math.ceil(faces.length / COLS)
  const scrollRef = useRef<HTMLDivElement>(null)
  const virtualizer = useVirtualizer({
    count: rows,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ROW_PX,
    overscan: OVERSCAN,
    initialRect: { width: 560, height: 288 },
  })
  const items = virtualizer.getVirtualItems()
  useFetchNearEnd(items[items.length - 1]?.index, rows, q.hasNextPage, q.isFetchingNextPage, () => void q.fetchNextPage())

  if (q.isPending) return <Skeleton role="status" aria-busy="true" aria-label={t("common.loading")} className="h-72 w-full" />
  if (q.isError) {
    return (
      <p role="alert" className="text-sm break-keep text-destructive">
        {t("people.faces.error")}
      </p>
    )
  }
  if (faces.length === 0) return <p className="py-8 text-center text-sm break-keep text-muted-foreground">{t("people.faces.empty")}</p>

  return (
    // relative: 스크롤 컨테이너 안의 absolute 자손이 바깥 조상 기준으로 배치되지 않게 한다
    <div ref={scrollRef} role="group" aria-label={t("people.faces.grid")} className="relative h-72 overflow-y-auto">
      <div className="relative w-full" style={{ height: virtualizer.getTotalSize() }}>
        {items.map((row) => (
          <div key={row.key} className="absolute top-0 left-0 flex w-full gap-1.5 px-1" style={{ height: row.size, transform: `translateY(${row.start}px)` }}>
            {faces.slice(row.index * COLS, row.index * COLS + COLS).map((f) => (
              <FaceCell key={f.faceId} face={f} selected={selected.has(f.faceId)} onToggle={() => onToggle(f.faceId)} />
            ))}
          </div>
        ))}
      </div>
    </div>
  )
}
