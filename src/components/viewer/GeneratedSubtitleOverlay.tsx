import type { SubtitleSegment } from "@/lib/ipc-contract-ai"
import { cn } from "@/lib/utils"
import { useMpvSegment, useVideoSegment } from "./useGeneratedClock"
import type { GeneratedSubtitleUi } from "./useGeneratedSubtitle"

const NONE: readonly SubtitleSegment[] = []

/** `<video>` 경로 — rAF 로 `currentTime` 을 읽는다. 표시 중이 아니면 구간을 비워 루프·구독을 두지 않는다 */
export function HtmlGeneratedSubtitle({ el, ui, fileShown }: { el: HTMLMediaElement | null; ui: GeneratedSubtitleUi; fileShown: boolean }) {
  const segment = useVideoSegment(el, ui.shown ? ui.segments : NONE)
  return <GeneratedSubtitleOverlay segment={segment} fileShown={fileShown} />
}

/** libmpv 경로 — 위치 이벤트(`timeMs`, 최대 5Hz)를 재생 중 보간한다 */
export function MpvGeneratedSubtitle({ ui, timeMs, playing, rate, fileShown }: { ui: GeneratedSubtitleUi; timeMs: number; playing: boolean; rate: number; fileShown: boolean }) {
  const segment = useMpvSegment(ui.shown ? ui.segments : NONE, timeMs, playing, rate)
  return <GeneratedSubtitleOverlay segment={segment} fileShown={fileShown} />
}

/**
 * 플레이어 영상 위에 겹치는 생성된 자막(부모는 `relative`). 자체 크기 컨테이너(`inset-0`)를 두고 글자 크기·여백을 무대 높이(`cqh`)에 비례시키며 최대 2줄로 제한한다. 텍스트는 React 텍스트 노드라 이스케이프가 필요 없다.
 * 위치: 자막 파일이 함께 표시되면 위쪽(파일 자막은 아래), 생성된 자막만 표시되면 아래쪽 — 오버레이 컨트롤이 보이는 동안(`group/player` 안의 `data-overlay-visible`)은 컨트롤 위로 올라간다(전체화면 컨트롤 포함 — 부모 pane 이 `data-idle` 로 컨트롤을 숨기면 다시 내려온다).
 * 시각 장식 겹침이라 포인터 이벤트를 받지 않는다(클릭은 재생 토글로 통과). `segment` 가 null 이면 아무것도 그리지 않는다.
 */
export function GeneratedSubtitleOverlay({ segment, fileShown }: { segment: SubtitleSegment | null; fileShown: boolean }) {
  if (segment === null) return null
  return (
    <div data-slot="generated-subtitle-stage" className="pointer-events-none absolute inset-0 [container-type:size]">
      <div
        data-slot="generated-subtitle"
        data-position={fileShown ? "top" : "bottom"}
        className={cn("pointer-events-none absolute inset-x-0 flex justify-center px-[clamp(8px,3cqh,24px)]", fileShown ? "top-[clamp(6px,4cqh,24px)]" : "bottom-[clamp(8px,5cqh,32px)] transition-[bottom] group-has-[[data-overlay-visible=true]]/player:bottom-28 group-data-[idle=true]/pane:bottom-[clamp(8px,5cqh,32px)]!")}
      >
        <p className="line-clamp-2 max-w-4/5 rounded-md bg-background/70 px-3 py-1 text-center text-[length:clamp(12px,6cqh,32px)] font-medium break-keep whitespace-pre-line text-foreground">{segment.text}</p>
      </div>
    </div>
  )
}
