import { Loader2, Search } from "lucide-react"
import { useEffect, useId, useState } from "react"
import { useTranslation } from "react-i18next"
import { Input } from "@/components/ui/input"
import { useStructFindNodes } from "@/hooks/useStruct"
import { formatNumber } from "@/lib/format"
import type { StructNodeMatch } from "@/lib/ipc-contract-plugin"
import { cn } from "@/lib/utils"

const DEBOUNCE_MS = 200

interface Props {
  pluginId: string
  providerId: string
  /** 후보를 걸러낸다(예: 합치기는 같은 깊이만) */
  accept?: (m: StructNodeMatch) => boolean
  selected: number | null
  onSelect: (m: StructNodeMatch) => void
}

/** 같은 구성 안에서 노드를 제목으로 찾아 하나 고르는 목록 — 이동·합치기 Dialog 가 함께 쓴다. 숨김 폴더에만 있는 노드는 서버가 돌려주지 않는다. */
export function StructNodePicker({ pluginId, providerId, accept, selected, onSelect }: Props) {
  const { t } = useTranslation()
  const inputId = useId()
  const [text, setText] = useState("")
  const [query, setQuery] = useState("")
  useEffect(() => {
    const id = setTimeout(() => setQuery(text.trim()), DEBOUNCE_MS)
    return () => clearTimeout(id)
  }, [text])
  const found = useStructFindNodes(pluginId, providerId, query, true)
  const items = (found.data ?? []).filter((m) => accept?.(m) ?? true)
  return (
    <div className="flex flex-col gap-2">
      <div className="relative">
        <Search aria-hidden="true" className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground" />
        <Input id={inputId} type="search" value={text} placeholder={t("struct.picker.placeholder")} aria-label={t("struct.picker.label")} className="pl-8" onChange={(e) => setText(e.target.value)} />
      </div>
      {found.isError ? (
        <p role="alert" className="text-xs text-destructive">
          {t("struct.loadError")}
        </p>
      ) : found.isPending ? (
        <p role="status" aria-busy="true" className="flex items-center gap-1.5 text-xs text-muted-foreground">
          <Loader2 aria-hidden="true" className="size-3.5 animate-spin" />
          {t("common.loading")}
        </p>
      ) : items.length === 0 ? (
        <p className="text-xs break-keep text-muted-foreground">{t("struct.picker.empty")}</p>
      ) : (
        <div role="radiogroup" aria-label={t("struct.picker.results")} className="relative flex max-h-64 flex-col gap-0.5 overflow-y-auto">
          {items.map((m) => (
            <button
              key={m.nodeId}
              type="button"
              role="radio"
              aria-checked={selected === m.nodeId}
              onClick={() => onSelect(m)}
              className={cn("flex items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm hover:bg-muted", selected === m.nodeId && "bg-accent text-accent-foreground")}
            >
              <span className="min-w-0 flex-1 truncate">{m.path.map((p) => p.title).join(" › ")}</span>
              <span className="text-xs text-muted-foreground tabular-nums">{formatNumber(m.count)}</span>
            </button>
          ))}
        </div>
      )}
    </div>
  )
}
