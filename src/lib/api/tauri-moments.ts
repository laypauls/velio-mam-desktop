import type { MomentsApi } from "@/lib/ipc-contract-moments"

type Call = <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>

/** 장면 검색 command 구현 — command 이름은 snake_case, 인자 키는 camelCase (`ipc-contract-moments.ts`). */
export function createTauriMoments(call: Call): MomentsApi {
  return {
    searchMoments: (req) => call("search_moments", { req }),
    momentCoverage: (req) => call("moment_coverage", { req }),
    exportSubtitle: (assetId, format, path) => call("export_subtitle", { assetId, format, path }),
  }
}
