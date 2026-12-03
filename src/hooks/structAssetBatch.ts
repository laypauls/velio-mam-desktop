import { STRUCT_ASSET_INFO_MAX, type StructAssetInfo } from "@/lib/ipc-contract-plugin"

type Fetch = (assetIds: number[]) => Promise<StructAssetInfo[]>

interface Waiter {
  resolve: (info: StructAssetInfo | null) => void
  reject: (e: unknown) => void
}

/** 짧은 시간 안에 요청된 자산 id 를 모아 `struct_asset_info` 한 번(≤200개)으로 묻는다 — 카드마다 호출(N+1)하지 않는다. */
export class AssetInfoBatcher {
  private pending = new Map<number, Waiter[]>()
  private timer: ReturnType<typeof setTimeout> | null = null

  constructor(
    private readonly fetch: Fetch,
    private readonly delayMs = 16,
  ) {}

  load(assetId: number): Promise<StructAssetInfo | null> {
    return new Promise((resolve, reject) => {
      const waiters = this.pending.get(assetId)
      if (waiters) waiters.push({ resolve, reject })
      else this.pending.set(assetId, [{ resolve, reject }])
      this.timer ??= setTimeout(() => this.flush(), this.delayMs)
    })
  }

  private flush(): void {
    this.timer = null
    const batch = this.pending
    this.pending = new Map()
    const ids = [...batch.keys()]
    for (let i = 0; i < ids.length; i += STRUCT_ASSET_INFO_MAX) {
      const chunk = ids.slice(i, i + STRUCT_ASSET_INFO_MAX)
      this.fetch(chunk).then(
        (rows) => {
          const byId = new Map(rows.map((r) => [r.assetId, r]))
          for (const id of chunk) for (const w of batch.get(id) ?? []) w.resolve(byId.get(id) ?? null)
        },
        (e: unknown) => {
          for (const id of chunk) for (const w of batch.get(id) ?? []) w.reject(e)
        },
      )
    }
  }
}
