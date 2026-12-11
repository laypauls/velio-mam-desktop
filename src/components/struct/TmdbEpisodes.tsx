import { useTranslation } from "react-i18next"
import type { TmdbEpisode } from "@/lib/ipc-tmdb"

/** 회차 목록(≤400) — 보유한 회차는 ●, 없는 회차는 ○ + "(보유 안 함)". 마커는 장식이고 보유 여부는 텍스트로도 전한다. */
export function TmdbEpisodes({ season, episodes }: { season: number | null; episodes: TmdbEpisode[] }) {
  const { t } = useTranslation()
  return (
    <section aria-label={t("tmdb.header.episodes")} className="flex flex-col gap-1">
      {season !== null && <p className="text-xs font-medium">{t("tmdb.header.seasonCount", { season, count: episodes.length })}</p>}
      <ul className="relative flex max-h-24 flex-wrap gap-x-4 gap-y-0.5 overflow-y-auto text-xs">
        {episodes.map((e) => (
          <li key={e.episode} className={e.local ? "" : "text-muted-foreground"}>
            <span aria-hidden="true">{e.local ? "●" : "○"} </span>
            {`E${String(e.episode).padStart(2, "0")} ${e.name}`}
            {!e.local && <span> {t("tmdb.header.notOwned")}</span>}
          </li>
        ))}
      </ul>
    </section>
  )
}
