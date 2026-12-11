import { Boxes } from "lucide-react"
import { useTranslation } from "react-i18next"
import { useLibraryGroup } from "@/hooks/useLibraryGroups"
import { formatNumber } from "@/lib/format"
import { useSearchStore } from "@/stores"
import { GroupModeToggle } from "./GroupModeToggle"

/**
 * 그룹 보기 위쪽 표시 — 시리즈 보기 `▣ TV · 시리즈 48개`, 파일 보기 `▣ TV · 4,362개`, 오른쪽에 `시리즈 | 모든 파일` 전환.
 * 그룹 보기가 아니면 그리지 않는다(그룹 안 구성 노드는 `StructBreadcrumb` 가 그린다).
 * `seriesCount` = 시리즈 보기의 시리즈 수(`SeriesGallery` 가 넘긴다, 아직 모르면 생략).
 */
export function GroupBreadcrumb({ seriesCount }: { seriesCount?: number }) {
  const view = useSearchStore((s) => s.view)
  if (view.kind !== "group") return null
  return <Crumb groupId={view.groupId} files={view.mode === "files"} seriesCount={seriesCount} />
}

function Crumb({ groupId, files, seriesCount }: { groupId: number; files: boolean; seriesCount?: number }) {
  const { t } = useTranslation()
  const group = useLibraryGroup(groupId)
  const count = files ? (group === undefined ? undefined : t("struct.count", { count: formatNumber(group.assetCount) })) : seriesCount === undefined ? undefined : t("series.count", { count: formatNumber(seriesCount) })
  return (
    <nav aria-label={t("libraryGroups.breadcrumb")} className="flex items-center gap-1 border-b border-border px-4 py-2 text-sm">
      <Boxes aria-hidden="true" className="size-4 shrink-0 text-muted-foreground" />
      <span aria-current="page" className="min-w-0 truncate font-medium">
        {group?.name ?? ""}
      </span>
      {count !== undefined && <span className="ml-1 text-xs text-muted-foreground tabular-nums">· {count}</span>}
      <GroupModeToggle groupId={groupId} files={files} />
    </nav>
  )
}
