import type { MamApi, ThumbSize } from "@/lib/ipc-contract"
import type { AnalysisChange } from "@/lib/ipc-contract-ai"
import type { FacesApi } from "@/lib/ipc-contract-faces"
import type { LibraryGroupsApi } from "@/lib/ipc-contract-groups"
import type { MomentsApi } from "@/lib/ipc-contract-moments"
import type { StructApi } from "@/lib/ipc-contract-plugin"

/** 커스텀 프로토콜 URL 빌더 — 썸네일(`mamthumb`)·원본 재생(`mammedia`)·얼굴 조각(`mamthumb` 의 `face-<faceId>`). */
export interface MediaUrls {
  thumbUrl(assetId: number, size: ThumbSize): string
  mediaUrl(assetId: number): string
  /** 얼굴 조각 이미지(WebP ~128px) — 얼굴 인식이 켜져 있을 때만 쓴다 */
  faceUrl(assetId: number, faceId: number): string
}

/** `ai://analysis` 구독 — 분석 상태가 바뀐 자산(최대 100개/이벤트)의 전체 단계 상태를 받는다. */
export interface AnalysisEvents {
  onAnalysisChanged(handler: (changes: AnalysisChange[]) => void): Promise<() => void>
}

/** 화면이 쓰는 API 묶음 (코어 command + URL 헬퍼 + 분석 이벤트 + 얼굴 인식 + 장면 검색 + 구성 보기 + 라이브러리 그룹). */
export type UiApi = MamApi & MediaUrls & AnalysisEvents & FacesApi & MomentsApi & StructApi & LibraryGroupsApi
