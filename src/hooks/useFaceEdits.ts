import { useQueryClient } from "@tanstack/react-query"
import { useCallback } from "react"
import { qk } from "./keys"

/** 인물·얼굴을 편집한 뒤 얼굴 관련 조회와 검색 결과를 다시 읽는다 (`faces://changed` 가 와도 중복 무해) */
export function useInvalidateFaces(): () => Promise<void> {
  const qc = useQueryClient()
  return useCallback(async () => {
    await Promise.all([qc.invalidateQueries({ queryKey: qk.facesAll }), qc.invalidateQueries({ queryKey: qk.search })])
  }, [qc])
}
