import { ScanSearch } from "lucide-react"
import { useEffect, useRef, useState } from "react"
import { useTranslation } from "react-i18next"
import { SEARCH_DEBOUNCE_MS } from "@/components/shell/SearchBox"
import { Input } from "@/components/ui/input"
import { useSceneRecent } from "@/hooks/useSceneRecent"
import { useScenesStore } from "@/stores/scenes"

/** 질의 최대 글자 수 (코어 `MAX_QUERY_CHARS`) */
export const MAX_QUERY_CHARS = 500

/** 장면 검색 입력 id — Ctrl+Shift+F 가 이 입력에 포커스한다 */
export const SCENE_SEARCH_INPUT_ID = "scene-search-input"

/**
 * 장면 검색 상자 — "장면" 배지 + 전용 placeholder. 키워드만 검색한다(입력 250ms 디바운스, Enter 는 즉시 + 최근 검색 기록).
 * 라이브러리 검색(`SearchBox`)과 상태를 공유하지 않는다 — 태그·인물 칩·최근 검색(SQLite)에 묶인 그쪽은 바꾸지 않는다.
 */
export function SceneSearchBox() {
  const { t } = useTranslation()
  const query = useScenesStore((s) => s.query)
  const setQuery = useScenesStore((s) => s.setQuery)
  const { add } = useSceneRecent()
  const [text, setText] = useState(query)
  const committed = useRef(query)

  // 최근 검색 클릭 등 외부에서 질의가 바뀌면 입력창에 반영
  useEffect(() => {
    committed.current = query
    setText((prev) => (prev.trim() === query ? prev : query))
  }, [query])

  useEffect(() => {
    if (text.trim() === committed.current) return
    const id = setTimeout(() => setQuery(text.trim()), SEARCH_DEBOUNCE_MS)
    return () => clearTimeout(id)
  }, [text, setQuery])

  const commit = () => {
    const q = text.trim()
    setQuery(q)
    if (q) add(q)
  }

  return (
    <div className="relative flex w-full min-w-0 max-w-xl flex-1 items-center">
      <span className="pointer-events-none absolute left-2 z-10 flex items-center gap-1 rounded-sm bg-accent px-1.5 py-0.5 text-xs font-medium text-accent-foreground">
        <ScanSearch aria-hidden="true" className="size-3.5" />
        {t("scenes.badge")}
      </span>
      <Input
        id={SCENE_SEARCH_INPUT_ID}
        type="search"
        aria-label={t("scenes.searchLabel")}
        placeholder={t("scenes.placeholder")}
        value={text}
        maxLength={MAX_QUERY_CHARS}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && !e.nativeEvent.isComposing) commit()
        }}
        className="pl-16"
      />
    </div>
  )
}
