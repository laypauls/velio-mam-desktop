import { useTranslation } from "react-i18next"
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group"
import { useSearchStore } from "@/stores"

/**
 * 그룹 보기 전환 — `시리즈`(카드 그리드, 기본) | `모든 파일`(연결 폴더 안 전체 파일 갤러리).
 * 시리즈 보기와 파일 보기 머리글이 함께 쓴다.
 */
export function GroupModeToggle({ groupId, files }: { groupId: number; files: boolean }) {
  const { t } = useTranslation()
  const setView = useSearchStore((s) => s.setView)
  return (
    <ToggleGroup
      type="single"
      variant="outline"
      size="sm"
      value={files ? "files" : "series"}
      aria-label={t("series.mode.label")}
      // 선택된 항목을 다시 누르면 빈 값이 온다 — 무시
      onValueChange={(v) => {
        if (v === "series") setView({ kind: "group", groupId })
        else if (v === "files") setView({ kind: "group", groupId, mode: "files" })
      }}
      className="ml-auto"
    >
      <ToggleGroupItem value="series">{t("series.mode.series")}</ToggleGroupItem>
      <ToggleGroupItem value="files">{t("series.mode.files")}</ToggleGroupItem>
    </ToggleGroup>
  )
}
