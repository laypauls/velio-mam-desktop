import { useRef, useState } from "react"
import { cn } from "@/lib/utils"
import { useViewStore } from "@/stores"
import { FullscreenButton } from "./FullscreenButton"
import { useFocusExclusion } from "./useFocusExclusion"
import { useFullscreenIdle } from "./useFullscreenIdle"
import type { MediaState } from "./useMediaState"
import { FrameStepControls, PlayControls, type ContentNav } from "./PlayControls"
import { PlayerSettingsMenu } from "./PlayerSettingsMenu"
import { PlayerTrack } from "./PlayerTrack"
import { RangeControls } from "./RangeControls"
import { SceneControls } from "./SceneControls"
import { SubtitleMenu } from "./SubtitleMenu"
import { TimePill } from "./TimePill"
import type { ControlsOverlay } from "./useControlsOverlay"
import type { SubtitleUi } from "./useSubtitles"
import type { RangeUi } from "./useRangeController"
import type { SceneUi } from "./useSceneController"
import { VolumeControl } from "./VolumeControl"
import { VolumeIndicator, useVolumeWheel } from "./useVolumeWheel"

export type { ContentNav } from "./PlayControls"

/** 컨트롤 바가 보여주는 상태와 호출하는 동작 — `<video>`/`<audio>` 요소와 내장 플레이어(IPC) 어댑터가 각각 이 모양을 채운다. */
export interface ControlsBinding {
  state: MediaState
  onTogglePlay: () => void
  onSeek: (seconds: number) => void
  /** 비동기(IPC)이면 Promise 를 돌려준다 — 프레임 이동 길게 누르기는 이전 이동이 끝난 뒤에 다음을 요청한다 */
  onStep: (dir: 1 | -1) => void | Promise<unknown>
  onRate: (rate: number) => void
  /** 0..1 */
  onVolume: (volume: number) => void
  onToggleMute: () => void
}

interface Props extends ControlsBinding {
  /** 메타데이터 로딩 전 길이(ms) — 요소가 아직 길이를 모를 때 쓴다 */
  fallbackDurationMs: number | null
  /** 프레임 이동 버튼 노출 (영상만) */
  frameStep: boolean
  /** 구간 박스·구간 그룹(시작/끝·"구간만"). 없으면 구간 UI 를 그리지 않는다 */
  ranges?: RangeUi
  /** 이전/다음 콘텐츠 버튼. 없으면(이동할 대상 없음) 그리지 않는다 */
  nav?: ContentNav
  /** 음량 변경 직후 잠깐 보일 음량(0..1) — 컨트롤 바 안에 표시 */
  volumeLevel?: number | null
  /** 표시기가 시스템 음량인지 / 시스템 음량 오류 문구 */
  volumeSystem?: boolean
  volumeError?: string | null
  /** 음소거 버튼·음량 슬라이더 위 휠 → (소수) 노치 + Shift(시스템 음량). 스테이지 휠과 같은 누적기(useVolumeNotches)를 넘긴다 */
  onVolumeNotches?: (notches: number, shift: boolean) => void
  /** 장면전환점 눈금·장면 그룹(추출 칩·이전/다음·토글)·우클릭 메뉴 (영상만). 없으면 그리지 않는다 */
  scene?: SceneUi
  /** 자막 버튼(CC)·메뉴 (영상만). 없으면 버튼을 그리지 않는다 */
  subtitles?: SubtitleUi
  /** 시작 전(포스터) 모드 — 재생·이전/다음 콘텐츠만 활성, 탐색·프레임 이동·배속·음량은 비활성. 오버레이 설정과 무관하게 항상 고정 배치 */
  idle?: boolean
  /** 영상 위 오버레이 배치 설정 — 영상(`frameStep`)이고 시작 전이 아닐 때만 적용한다. 없으면 항상 고정 배치(⚙ 메뉴에 토글도 없다) */
  overlay?: ControlsOverlay
}

/**
 * 영상·음성 공통 컨트롤 바 — 위 줄: 탐색 트랙(전체 폭), 아래 줄: `재생 · 다음 · 음량 · (시간 · 장면) · 프레임 이동 · (구간)` … `CC · ⚙ · 전체화면`.
 * 배속·자막 트랙·장면 표시·구간만·오버레이 배치는 ⚙ 메뉴에 있다. 브라우저 기본 controls 는 쓰지 않는다.
 * 배치: 기본은 영상 아래 고정. 설정이 켜진 영상은 영상 위 하단 그라데이션 오버레이이고 재생 중 마우스가 2.5초 멈추면 숨긴다
 * (정지·메뉴 열림·컨트롤 hover 중에는 유지). 오버레이가 보이는 동안 `data-overlay-visible` 로 알려 생성된 자막이 위로 비켜난다.
 * 전체화면은 설정과 무관하게 항상 오버레이(부모 pane 의 `data-idle` 로 숨김).
 */
export function MediaControls({ state, fallbackDurationMs, frameStep, ranges, nav, volumeLevel, volumeSystem, volumeError, onVolumeNotches, subtitles, scene, onTogglePlay, onSeek, onStep, onRate, onVolume, onToggleMute, idle = false, overlay }: Props) {
  const root = useRef<HTMLDivElement>(null)
  useFocusExclusion(root)
  const [volumeBox, setVolumeBox] = useState<HTMLDivElement | null>(null)
  useVolumeWheel(volumeBox, (notches, shift) => onVolumeNotches?.(notches, shift))
  const duration = Number.isFinite(state.duration) && state.duration > 0 ? state.duration : (fallbackDurationMs ?? 0) / 1000
  const fullscreen = useViewStore((s) => s.fullscreen)
  // 오버레이 배치(전체화면은 별도 경로) — 재생 중이면 마우스가 멈춘 뒤 숨긴다
  const floating = overlay?.enabled === true && frameStep && !idle && !fullscreen
  const hidden = useFullscreenIdle(floating && !state.paused)
  return (
    <div
      ref={root}
      data-player-controls=""
      data-overlay-visible={floating && !hidden ? "true" : undefined}
      className={cn(
        "@container flex flex-col gap-1 px-4 py-2",
        // 고정 배치: 영상 아래 카드색 바. 오버레이는 그라데이션만(배경색을 깔면 그라데이션이 가려진다)
        !floating && "border-t border-border bg-card",
        // 전체화면: 영상 위 하단 오버레이 — 마우스가 멈추면(부모 pane 의 data-idle) 숨긴다. 영상 영역 크기는 그대로라 렌더 크기가 흔들리지 않는다
        fullscreen && "absolute inset-x-0 bottom-0 z-10 bg-card/90 transition-[opacity,visibility] group-data-[idle=true]/pane:invisible group-data-[idle=true]/pane:opacity-0",
        floating && "absolute inset-x-0 bottom-0 z-10 bg-linear-to-t from-background/90 via-background/60 to-transparent pt-8 transition-[opacity,visibility]",
        floating && hidden && "invisible opacity-0"
      )}
    >
      <PlayerTrack currentSec={state.currentTime} durationSec={duration} onSeek={onSeek} ranges={ranges} scene={scene} disabled={idle} overlay={floating} />
      <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
        <PlayControls paused={state.paused} nav={nav} onTogglePlay={onTogglePlay} />
        <VolumeControl volume={state.volume} muted={state.muted} disabled={idle} onVolume={onVolume} onToggleMute={onToggleMute} boxRef={setVolumeBox} />
        <TimePill currentSec={state.currentTime} totalSec={duration} scene={scene} />
        {frameStep && <FrameStepControls disabled={idle} onStep={onStep} />}
        {ranges && <RangeControls ui={ranges} />}
        {scene && <SceneControls ui={scene} />}
        <div className="relative ml-auto flex items-center gap-1">
          {(volumeLevel !== undefined || volumeError != null) && <VolumeIndicator level={volumeLevel ?? null} system={volumeSystem} error={volumeError} className="top-1/2 right-full mr-2 -translate-y-1/2" />}
          {subtitles && <SubtitleMenu ui={subtitles} />}
          <PlayerSettingsMenu rate={state.rate} onRate={onRate} disabled={idle} subtitles={subtitles} scene={scene} ranges={ranges} overlay={frameStep ? overlay : undefined} />
          <FullscreenButton />
        </div>
      </div>
    </div>
  )
}
