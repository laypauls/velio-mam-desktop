import type { UiApi } from "@/lib/api"
import { createMockApi } from "@/lib/api/mock"
import type { MockMomentSeed, MockMomentsOptions } from "@/lib/api/mock-moments"
import type { MomentSearchRequest } from "@/lib/ipc-contract-moments"
import { DEFAULT_FILTERS, DEFAULT_SORT } from "@/stores/search"

/** 같은 시드·개수의 합성 DB 는 결정적이라, 탐색용 인스턴스로 유형별 자산 id 를 미리 알아 둔다 */
export async function idsByType(count: number): Promise<{ video: number[]; audio: number[] }> {
  const probe = createMockApi({ count })
  const pick = async (type: "video" | "audio") => {
    const page = await probe.searchAssets({ query: "", filters: { ...DEFAULT_FILTERS, mediaTypes: [type], includeOffline: false }, sort: DEFAULT_SORT, limit: 100, cursor: null })
    return page.items.map((i) => i.assetId)
  }
  return { video: await pick("video"), audio: await pick("audio") }
}

export const COUNT = 60

export interface SceneFixture {
  api: UiApi
  video: [number, number]
  audio: number
  seeds: MockMomentSeed[]
}

/**
 * 장면 검색 mock — 동영상 2개(첫 파일 4구간·둘째 1구간)와 음성 1개의 자막 구간을 시드한다.
 * 질의 "예산" 은 모든 시드에 일치한다.
 */
export async function sceneFixture(extra: Partial<MockMomentsOptions> = {}): Promise<SceneFixture> {
  const ids = await idsByType(COUNT)
  const [v1, v2] = ids.video
  const [a1] = ids.audio
  const seeds: MockMomentSeed[] = [
    { assetId: v1, startMs: 192_000, endMs: 220_000, text: "그러면 내년도 예산 삭감 폭은 10% 안팎으로 보고 드리겠습니다" },
    { assetId: v1, startMs: 2_465_000, endMs: 2_482_000, text: "삭감된 예산은 하반기에 다시 검토하는 걸로 하죠" },
    { assetId: v1, startMs: 3_520_000, endMs: 3_546_000, text: "예산 삭감에 반대하는 의견도 정리해서 공유 부탁드립니다" },
    { assetId: v1, startMs: 3_600_000, endMs: 3_620_000, text: "네 번째 예산 이야기입니다" },
    { assetId: v2, startMs: 905_000, endMs: 921_000, text: "예산이 줄어드니까 우선순위를 다시 정해야 했죠" },
    { assetId: a1, startMs: 351_000, endMs: 370_000, text: "예산 얘기를 하자면 삭감보다는 재배치에 가깝습니다" },
  ]
  const api = createMockApi({ count: COUNT, moments: { seeds, ...extra } })
  return { api, video: [v1, v2], audio: a1, seeds }
}

/** 장면 검색 요청 기본값 */
export function momentReq(over: Partial<MomentSearchRequest> = {}): MomentSearchRequest {
  return { query: "예산", scope: { media: "all", excludedFolderIds: [] }, filters: DEFAULT_FILTERS, sort: "relevance", limit: 30, ...over }
}
