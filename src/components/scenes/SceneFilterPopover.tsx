import { ListFilter } from "lucide-react"
import { useState } from "react"
import { useTranslation } from "react-i18next"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover"
import { dateCodec, FilterRange, numberCodec } from "@/components/shell/FilterRange"
import { CheckRow, Row } from "@/components/shell/FilterPopover"
import { FilterRatingRow } from "@/components/shell/FilterRatingRow"
import { sceneFilterCount, useScenesStore } from "@/stores/scenes"

const MB = 1024 * 1024
const bytesCodec = numberCodec(MB)
const secondsCodec = numberCodec(1000)

/**
 * 장면 검색 필터 — 기존 필터 팝오버의 행을 재사용한다. 포함: 오프라인·파일 없음, 즐겨찾기, 별점, 촬영일, 크기, 파일 길이, 장면 길이.
 * 유형·폴더는 사이드바(범위), 인물·사용자 필드는 이번 단계 제외. 변경 즉시 반영.
 */
export function SceneFilterPopover() {
  const { t } = useTranslation()
  const filters = useScenesStore((s) => s.filters)
  const momentMin = useScenesStore((s) => s.momentMinMs)
  const momentMax = useScenesStore((s) => s.momentMaxMs)
  const patch = useScenesStore((s) => s.patchFilters)
  const setRange = useScenesStore((s) => s.setMomentRange)
  const reset = useScenesStore((s) => s.resetFilters)
  const [resetKey, setResetKey] = useState(0)
  const count = sceneFilterCount({ filters, momentMinMs: momentMin, momentMaxMs: momentMax })

  return (
    <Popover>
      <PopoverTrigger asChild>
        <Button variant="outline" aria-label={t("filter.label")}>
          <ListFilter aria-hidden="true" />
          <span className="@max-[706px]:hidden">{t("filter.label")}</span>
          {count > 0 && (
            <Badge className="rounded-sm px-1.5" aria-label={t("filter.active", { count })}>
              {count}
            </Badge>
          )}
        </Button>
      </PopoverTrigger>
      <PopoverContent align="start" className="relative flex max-h-(--radix-popover-content-available-height) w-96 flex-col gap-3 overflow-y-auto">
        <div key={resetKey} className="flex flex-col gap-3">
          <Row label={t("filter.availability")}>
            <CheckRow id="sf-offline" label={t("filter.includeOffline")} checked={filters.includeOffline} onChange={(v) => patch({ includeOffline: v })} />
            <CheckRow id="sf-missing" label={t("filter.includeMissing")} checked={filters.includeMissing} onChange={(v) => patch({ includeMissing: v })} />
          </Row>
          <CheckRow id="sf-fav" label={t("filter.favoritesOnly")} checked={filters.favoritesOnly} onChange={(v) => patch({ favoritesOnly: v })} />
          <FilterRatingRow label={t("filter.rating")} min={filters.ratingMin} max={filters.ratingMax} onApply={(a, b) => patch({ ratingMin: a, ratingMax: b })} />
          <FilterRange
            label={t("filter.captured")}
            minLabel={t("filter.capturedFrom")}
            maxLabel={t("filter.capturedTo")}
            codec={dateCodec}
            min={filters.capturedFrom}
            max={filters.capturedTo}
            onApply={(a, b) => patch({ capturedFrom: a, capturedTo: b })}
          />
          <FilterRange
            label={t("filter.size")}
            minLabel={t("filter.sizeMin")}
            maxLabel={t("filter.sizeMax")}
            codec={bytesCodec}
            min={filters.sizeMin}
            max={filters.sizeMax}
            inputClassName="w-24"
            onApply={(a, b) => patch({ sizeMin: a, sizeMax: b })}
          />
          <FilterRange
            label={t("filter.duration")}
            minLabel={t("filter.durationMin")}
            maxLabel={t("filter.durationMax")}
            codec={secondsCodec}
            min={filters.durationMinMs}
            max={filters.durationMaxMs}
            inputClassName="w-24"
            onApply={(a, b) => patch({ durationMinMs: a, durationMaxMs: b })}
          />
          <FilterRange
            label={t("scenes.filter.momentLength")}
            minLabel={t("scenes.filter.momentMin")}
            maxLabel={t("scenes.filter.momentMax")}
            codec={secondsCodec}
            min={momentMin}
            max={momentMax}
            inputClassName="w-24"
            onApply={setRange}
          />
        </div>
        <Button
          variant="ghost"
          size="sm"
          className="self-end"
          onClick={() => {
            reset()
            setResetKey((k) => k + 1)
          }}
        >
          {t("filter.reset")}
        </Button>
      </PopoverContent>
    </Popover>
  )
}
