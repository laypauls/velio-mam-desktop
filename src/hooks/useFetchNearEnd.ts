import { useEffect } from "react"

/** 가상 스크롤의 마지막 보이는 행이 끝에 가까워지면 다음 페이지를 읽는다 */
export function useFetchNearEnd(lastVisible: number | undefined, total: number, hasNext: boolean, fetching: boolean, fetchNext: () => void, margin = 3): void {
  useEffect(() => {
    if (hasNext && !fetching && lastVisible !== undefined && lastVisible >= total - 1 - margin) fetchNext()
  }, [lastVisible, total, hasNext, fetching, fetchNext, margin])
}
