import { useMemo } from "react"
import { useTranslation } from "react-i18next"
import { PersonAvatar } from "@/components/people/PersonAvatar"
import { personName } from "@/components/people/personName"
import { useAssetFaces, useFacesEnabled } from "@/hooks/useFaces"
import type { AssetFace } from "@/lib/ipc-contract-faces"
import { personIdsOrUndefined } from "@/lib/personFilter"
import { useSearchStore } from "@/stores"

/** 한 번에 보이는 칩 수 — 나머지는 "+N" */
const MAX_CHIPS = 6

interface PersonGroup {
  personId: number
  name: string | null
  /** 대표(첫) 얼굴 */
  face: AssetFace
}

/** 얼굴을 인물별로 묶는다 — 인물이 없는 얼굴은 `unassigned` 개수로 센다 */
export function groupFaces(faces: readonly AssetFace[]): { groups: PersonGroup[]; unassigned: number } {
  const byPerson = new Map<number, PersonGroup>()
  let unassigned = 0
  for (const f of faces) {
    if (f.personId === null) {
      unassigned++
      continue
    }
    const g = byPerson.get(f.personId)
    if (!g) byPerson.set(f.personId, { personId: f.personId, name: f.personName, face: f })
  }
  return { groups: [...byPerson.values()], unassigned }
}

/**
 * 상세 패널의 "인물" 칩 — 얼굴 인식이 켜져 있고 이 자산에 얼굴이 있을 때만 보인다.
 * 칩 클릭 = 그 인물로 필터. 얼굴 분석은 이미지만 대상이라 영상 등장 시각 버튼은 없다.
 */
export function PersonChips({ assetId }: { assetId: number }) {
  const { t } = useTranslation()
  const enabled = useFacesEnabled() === true
  const faces = useAssetFaces(assetId, enabled)
  const patchFilters = useSearchStore((s) => s.patchFilters)
  const { groups, unassigned } = useMemo(() => groupFaces(faces.data ?? []), [faces.data])
  if (!enabled || (groups.length === 0 && unassigned === 0)) return null
  const shown = groups.slice(0, MAX_CHIPS)
  const rest = groups.length - shown.length

  return (
    <section aria-label={t("people.detail.title")} className="mb-3 flex flex-col gap-1.5">
      <h3 className="text-xs font-medium text-muted-foreground">{t("people.detail.title")}</h3>
      <ul className="flex flex-wrap items-center gap-1.5">
        {shown.map((g) => {
          const name = personName(t, g.name)
          return (
            <li key={g.personId} className="flex items-center rounded-full bg-secondary text-secondary-foreground">
              <button
                type="button"
                aria-label={t("people.detail.filter", { name })}
                onClick={() => patchFilters({ personIds: personIdsOrUndefined([g.personId]) })}
                className="flex items-center gap-1.5 rounded-full py-0.5 pr-2 pl-0.5 text-xs hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:outline-none"
              >
                <PersonAvatar assetId={g.face.assetId} faceId={g.face.faceId} className="size-5 rounded-full" />
                <span className="max-w-32 truncate">{name}</span>
              </button>
            </li>
          )
        })}
        {rest > 0 && <li className="text-xs text-muted-foreground">{t("people.detail.more", { count: rest })}</li>}
        {unassigned > 0 && <li className="text-xs text-muted-foreground">{t("people.detail.unassigned", { count: unassigned })}</li>}
      </ul>
    </section>
  )
}
