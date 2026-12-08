import { Loader2, Search } from "lucide-react"
import { useState, type FormEvent } from "react"
import { useTranslation } from "react-i18next"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { RadioGroup, RadioGroupItem } from "@/components/ui/radio-group"
import { useTmdbSearch, useTmdbSetLink } from "@/hooks/useTmdb"
import { tmdbErrorKey } from "@/lib/errors-tmdb"
import { formatNumber } from "@/lib/format"
import type { TmdbSearchItem } from "@/lib/ipc-tmdb"

interface Props {
  open: boolean
  onClose: () => void
  /** 노드 소유자 — 연결 저장(`tmdb_set_link`) */
  pluginId: string
  /** 보강 플러그인 — 검색(`tmdb_search`)의 동의·키 주체 */
  tmdbPluginId: string
  providerId: string
  nodeId: number
  /** 검색어 기본값 — 구성 노드 제목 */
  nodeTitle: string
  /** 이 노드(하위 포함)의 자산 수 — "회차 N개가 연결됩니다" 안내 */
  count: number
}

const itemKey = (i: TmdbSearchItem) => `${i.mediaType}:${i.tmdbId}`

/** "제목 (연도) · 원제 · 국가" — 텍스트만(Q6). 원제가 같으면 생략 */
function itemLabel(i: TmdbSearchItem): string {
  const head = i.year === null ? i.title : `${i.title} (${i.year})`
  const parts = [head, i.originalTitle !== i.title ? i.originalTitle : "", i.originCountry.join(", ")].filter((p) => p !== "")
  return parts.join(" · ")
}

/**
 * 연결 변경 — 검색어를 입력하고 [검색]을 누르면 TMDB 후보(TV·영화 통합, 종류 배지)를 텍스트로 보여 주고, 하나를 골라 사용자 고정 연결로 저장한다.
 * 입력 중에는 자동 검색하지 않는다(요청 수 절약). 오류는 Dialog 안 인라인(동의·키·오프라인·서비스 오류 번역).
 * 파괴적 작업이 아니므로 비밀번호·AlertDialog 가 필요 없다(원본과 무관).
 */
export function TmdbLinkDialog({ open, onClose, pluginId, tmdbPluginId, providerId, nodeId, nodeTitle, count }: Props) {
  const { t } = useTranslation()
  const [query, setQuery] = useState(nodeTitle)
  const [picked, setPicked] = useState<string | null>(null)
  const search = useTmdbSearch(tmdbPluginId)
  const link = useTmdbSetLink(pluginId, providerId)
  const items = search.data?.items ?? []
  const busy = search.isPending || link.isPending
  const error = search.isError ? search.error : link.isError ? link.error : null
  const pickedItem = items.find((i) => itemKey(i) === picked) ?? null

  const close = () => {
    search.reset()
    link.reset()
    setPicked(null)
    onClose()
  }
  const submit = (e: FormEvent) => {
    e.preventDefault()
    if (query.trim() === "" || busy) return
    setPicked(null)
    link.reset()
    search.mutate({ query: query.trim() })
  }
  return (
    <Dialog open={open} onOpenChange={(o) => !o && !busy && close()}>
      <DialogContent className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>{t("tmdb.link.title", { name: nodeTitle })}</DialogTitle>
          <DialogDescription className="break-keep">{t("tmdb.link.description")}</DialogDescription>
        </DialogHeader>
        <form onSubmit={submit} className="flex flex-col gap-3">
          <div className="flex items-center gap-2">
            <Input aria-label={t("tmdb.link.query")} value={query} maxLength={100} onChange={(e) => setQuery(e.target.value)} disabled={busy} />
            <Button type="submit" variant="outline" aria-busy={search.isPending} disabled={busy || query.trim() === ""}>
              {search.isPending ? <Loader2 aria-hidden="true" className="animate-spin" /> : <Search aria-hidden="true" />}
              {t("tmdb.link.search")}
            </Button>
          </div>
        </form>
        {search.isSuccess && items.length === 0 && <p className="text-sm break-keep text-muted-foreground">{t("tmdb.link.empty")}</p>}
        {items.length > 0 && (
          <RadioGroup value={picked ?? ""} onValueChange={setPicked} aria-label={t("tmdb.link.results")} className="relative max-h-64 gap-1 overflow-y-auto">
            {items.map((i) => (
              <div key={itemKey(i)} className="flex items-start gap-2 rounded-md p-1.5 hover:bg-muted">
                <RadioGroupItem id={`tmdb-link-${itemKey(i)}`} value={itemKey(i)} className="mt-0.5" />
                <Label htmlFor={`tmdb-link-${itemKey(i)}`} className="!items-start text-sm font-normal break-keep">
                  <Badge variant="outline" className="shrink-0 rounded-sm">
                    {t(`tmdb.link.type_${i.mediaType}`)}
                  </Badge>{" "}
                  {itemLabel(i)}
                </Label>
              </div>
            ))}
          </RadioGroup>
        )}
        {pickedItem && <p className="text-sm break-keep">{t("tmdb.link.note", { count: formatNumber(count) })}</p>}
        {error !== null && (
          <p role="alert" className="text-sm break-keep text-destructive">
            {t(tmdbErrorKey(error))}
          </p>
        )}
        <DialogFooter>
          <Button variant="outline" disabled={busy} onClick={close}>
            {t("common.cancel")}
          </Button>
          <Button
            aria-busy={link.isPending}
            disabled={pickedItem === null || busy}
            onClick={() => pickedItem && link.mutate({ nodeId, target: { mediaType: pickedItem.mediaType, tmdbId: pickedItem.tmdbId } }, { onSuccess: close })}
          >
            {link.isPending && <Loader2 aria-hidden="true" className="animate-spin" />}
            {t("tmdb.link.confirm")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
