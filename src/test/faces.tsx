import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { render } from "@testing-library/react"
import type { ReactElement } from "react"
import { ApiProvider, type UiApi } from "@/lib/api"
import { createMockApi } from "@/lib/api/mock"
import type { MockFacesOptions } from "@/lib/api/mock-faces"
import { resetAllStores } from "@/stores"

/** 얼굴 인식 시드가 있는 mock API (자산 수는 작게) */
export function facesApi(faces: MockFacesOptions = {}): UiApi {
  return createMockApi({ count: 50, faces })
}

/** 인물 3명(홍길동 4얼굴·김영희 2얼굴·이름 없음 1얼굴) + 미분류 3얼굴이 있는, 켜진 상태 */
export const SEEDED: MockFacesOptions = {
  enabled: true,
  noticeAccepted: true,
  persons: [
    { name: "홍길동", faces: 4, assetIds: [1, 2, 3, 4] },
    { name: "김영희", faces: 2, assetIds: [5, 6] },
    { name: null, faces: 1, assetIds: [7] },
  ],
  unassigned: 3,
}

/** 컴포넌트 단독 렌더 — 스토어 초기화 + API·QueryClient 제공 (jsdom 레이아웃은 `stubLayout()` 으로 고정할 것) */
export function renderWithApi(ui: ReactElement, api: UiApi) {
  resetAllStores()
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false, refetchOnWindowFocus: false } } })
  return render(
    <QueryClientProvider client={queryClient}>
      <ApiProvider api={api}>{ui}</ApiProvider>
    </QueryClientProvider>,
  )
}
