import { useVirtualizer } from "@tanstack/react-virtual"
import { LocateFixed } from "lucide-react"
import { useEffect, useMemo, useState } from "react"
import { useTranslation } from "react-i18next"
import { languageText } from "@/components/ai/labels"
import { HighlightedText } from "@/components/common/HighlightedText"
import { generatedSegmentsOf } from "./generatedSegmentsOf"
import { Button } from "@/components/ui/button"
import { Skeleton } from "@/components/ui/skeleton"
import { useAssetAi } from "@/hooks/useAi"
import { formatDuration } from "@/lib/format"
import type { SubtitleSegment } from "@/lib/ipc-contract-ai"
import { cn } from "@/lib/utils"
import { useViewStore } from "@/stores/view"
import { SubtitleExportMenu } from "./SubtitleExportMenu"
import { SubtitleFind } from "./SubtitleFind"
import { findRanges, findSegmentMatches, stepMatch } from "./subtitleSearch"
import { usePlayerSegment } from "./usePlayerSegment"

const LINE_ESTIMATE = 44
const OVERSCAN = 8

interface LinesProps {
  assetId: number
  segments: readonly SubtitleSegment[]
  language: string
}

/** 자막 문장 목록 + 찾기 + 내보내기. 재생 위치의 문장을 강조하고 따라 스크롤한다(사용자가 스크롤하면 멈추고 "현재 위치로" 로 재개). */
function SubtitleLines({ assetId, segments, language }: LinesProps) {
  const { t } = useTranslation()
  const seek = useViewStore((s) => s.seekPreview)
  const [query, setQuery] = useState("")
  const [pos, setPos] = useState(-1)
  const [follow, setFollow] = useState(true)
  const [scroller, setScroller] = useState<HTMLDivElement | null>(null)
  const texts = useMemo(() => segments.map((s) => s.text), [segments])
  const matches = useMemo(() => findSegmentMatches(texts, query), [texts, query])
  const active = usePlayerSegment(assetId, segments)
  const activeIndex = active === null ? -1 : segments.indexOf(active)
  const findIndex = pos >= 0 && pos < matches.length ? matches[pos] : -1

  const virtualizer = useVirtualizer({
    count: segments.length,
    getScrollElement: () => scroller,
    estimateSize: () => LINE_ESTIMATE,
    overscan: OVERSCAN,
    initialRect: { width: 400, height: 320 },
  })

  // 따라가기 — 재생 문장이 바뀔 때만(사용자가 스크롤을 잡고 있으면 건드리지 않는다)
  useEffect(() => {
    if (follow && activeIndex >= 0) virtualizer.scrollToIndex(activeIndex, { align: "center" })
  }, [follow, activeIndex, virtualizer])

  const changeQuery = (q: string) => {
    setQuery(q)
    setPos(findSegmentMatches(texts, q).length > 0 ? 0 : -1)
    if (q.trim() !== "") setFollow(false)
  }
  const step = (delta: 1 | -1) => {
    const next = stepMatch(pos, matches.length, delta)
    setPos(next)
    setFollow(false)
    if (next >= 0) virtualizer.scrollToIndex(matches[next], { align: "center" })
  }
  const stopFollowing = () => setFollow(false)
  const resume = () => {
    setFollow(true)
    if (activeIndex >= 0) virtualizer.scrollToIndex(activeIndex, { align: "center" })
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-2">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h3 className="text-xs font-medium text-muted-foreground">{t("ai.subtitle.titleLang", { lang: languageText(t, language) })}</h3>
        <SubtitleExportMenu assetId={assetId} language={language} />
      </div>
      <SubtitleFind query={query} onQueryChange={changeQuery} count={matches.length} current={pos} onStep={step} />
      {/* relative: 스크롤 컨테이너 안의 absolute 자손이 바깥 조상 기준으로 배치되지 않게 한다 */}
      <div className="relative min-h-0 flex-1">
        <div
          ref={setScroller}
          role="list"
          aria-label={t("ai.subtitle.segments")}
          onWheel={stopFollowing}
          onPointerDown={stopFollowing}
          onTouchMove={stopFollowing}
          className="relative h-full overflow-y-auto"
        >
          <div className="relative w-full" style={{ height: virtualizer.getTotalSize() }}>
            {virtualizer.getVirtualItems().map((v) => {
              const s = segments[v.index]
              const text = s.text.normalize("NFC")
              return (
                <div key={v.key} role="listitem" data-index={v.index} ref={virtualizer.measureElement} className="absolute top-0 left-0 w-full" style={{ transform: `translateY(${v.start}px)` }}>
                  <button
                    type="button"
                    aria-current={v.index === activeIndex ? "true" : undefined}
                    data-find-current={v.index === findIndex ? "true" : undefined}
                    aria-label={t("ai.subtitle.seek", { time: formatDuration(s.startMs), text: s.text })}
                    onClick={() => {
                      setFollow(true)
                      seek(assetId, s.startMs)
                    }}
                    className={cn(
                      "flex w-full items-start gap-2 rounded-md px-1.5 py-1 text-left text-sm hover:bg-muted",
                      v.index === activeIndex && "bg-accent text-accent-foreground",
                      v.index === findIndex && "outline-2 -outline-offset-2 outline-ring"
                    )}
                  >
                    <span className="shrink-0 text-xs text-muted-foreground tabular-nums">{formatDuration(s.startMs)}</span>
                    <span className="min-w-0 flex-1 break-words select-text">
                      <HighlightedText text={text} highlights={findRanges(text, query)} />
                    </span>
                  </button>
                </div>
              )
            })}
          </div>
        </div>
        {!follow && activeIndex >= 0 && (
          <Button size="xs" variant="secondary" onClick={resume} className="absolute right-3 bottom-3 shadow-md">
            <LocateFixed aria-hidden="true" />
            {t("ai.subtitle.panel.followCurrent")}
          </Button>
        )}
      </div>
    </div>
  )
}

/**
 * 자막 패널 — 한 자산의 생성된 자막(원문)을 문장 목록으로 보여 준다. 상세 패널 AI 탭과 장면 검색 미리보기가 같은 컴포넌트를 쓴다.
 * 자막이 없으면 안내만 보인다. 부모가 높이를 정한다(`min-h-0 flex-1` 로 채운다).
 */
export function SubtitlePanel({ assetId, className }: { assetId: number; className?: string }) {
  const { t } = useTranslation()
  const ai = useAssetAi(assetId)
  const transcript = ai.data?.transcript ?? null
  const segments = useMemo(() => generatedSegmentsOf(transcript), [transcript])
  return (
    <section aria-label={t("ai.subtitle.panel.title")} className={cn("flex min-h-0 flex-1 flex-col", className)}>
      {ai.isPending ? (
        <Skeleton role="status" aria-busy="true" aria-label={t("common.loading")} className="h-24 w-full" />
      ) : ai.isError ? (
        <p role="alert" className="text-sm break-keep text-destructive">
          {t("ai.loadError")}
        </p>
      ) : transcript === null || segments.length === 0 ? (
        <p className="text-sm break-keep text-muted-foreground">{t("ai.subtitle.none")}</p>
      ) : (
        <SubtitleLines assetId={assetId} segments={segments} language={transcript.language} />
      )}
    </section>
  )
}
