import { Mic, ScanSearch } from "lucide-react"
import { useTranslation } from "react-i18next"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { useSceneRecent } from "@/hooks/useSceneRecent"
import { useScenesStore } from "@/stores/scenes"

const EXAMPLES = [1, 2, 3, 4] as const

/** 장면 검색 시작 화면 — 검색어가 없을 때. 설명 · 예시 검색어(누르면 검색) · 찾는 방법 안내. */
export function SceneStart() {
  const { t } = useTranslation()
  const setQuery = useScenesStore((s) => s.setQuery)
  const { add } = useSceneRecent()
  const run = (q: string) => {
    setQuery(q)
    add(q)
  }
  return (
    <div className="relative flex h-full flex-col items-center justify-center gap-4 overflow-y-auto p-8 text-center">
      <ScanSearch aria-hidden="true" className="size-12 text-muted-foreground" />
      <h2 className="text-base font-medium break-keep">{t("scenes.start.title")}</h2>
      <p className="max-w-md text-sm break-keep text-muted-foreground">{t("scenes.start.desc")}</p>
      <ul aria-label={t("scenes.start.title")} className="flex flex-wrap justify-center gap-2">
        {EXAMPLES.map((n) => (
          <li key={n}>
            <Button size="sm" variant="outline" onClick={() => run(t(`scenes.start.example${n}`))}>
              {t(`scenes.start.example${n}`)}
            </Button>
          </li>
        ))}
      </ul>
      <div className="grid max-w-xl gap-3 text-left sm:grid-cols-2">
        <section className="rounded-lg border border-border p-3">
          <h3 className="flex items-center gap-1.5 text-sm font-medium">
            <Mic aria-hidden="true" className="size-4" />
            {t("scenes.start.speechTitle")}
          </h3>
          <p className="mt-1 text-xs break-keep text-muted-foreground">{t("scenes.start.speechDesc")}</p>
        </section>
        <section className="rounded-lg border border-dashed border-border p-3">
          <h3 className="flex items-center gap-1.5 text-sm font-medium text-muted-foreground">
            <ScanSearch aria-hidden="true" className="size-4" />
            {t("scenes.start.visualTitle")}
            <Badge variant="outline" className="rounded-sm">
              {t("common.roadmap")}
            </Badge>
          </h3>
          <p className="mt-1 text-xs break-keep text-muted-foreground">{t("scenes.start.visualDesc")}</p>
        </section>
      </div>
      <p className="text-xs break-keep text-muted-foreground">{t("scenes.shortcutHint")}</p>
    </div>
  )
}
