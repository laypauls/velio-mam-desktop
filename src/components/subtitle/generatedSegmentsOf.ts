import { sortSegments } from "@/components/viewer/generatedSegments"
import type { Subtitle, SubtitleSegment } from "@/lib/ipc-contract-ai"

const NONE: readonly SubtitleSegment[] = []

/** 전사(자막) → 시작 시각 순 구간. 없으면 빈 배열(같은 참조) */
export function generatedSegmentsOf(transcript: Subtitle | null): readonly SubtitleSegment[] {
  return transcript ? sortSegments(transcript.segments) : NONE
}
