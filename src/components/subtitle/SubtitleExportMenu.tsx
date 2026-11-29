import { Download } from "lucide-react"
import { useTranslation } from "react-i18next"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu"
import { useAssetDetail } from "@/hooks/useAssetDetail"
import { useApi } from "@/lib/api"
import { errorKey, isCommandError } from "@/lib/errors"
import type { SubtitleExportFormat } from "@/lib/ipc-contract-moments"
import { defaultSubtitleName } from "./subtitleSearch"

/** 코어가 `invalid_input` 의 메시지로 돌려주는 사유 (경로 미포함) */
export const EXISTS_IN_MANAGED = "exists_in_managed_folder"
export const IN_APP_DATA = "destPath is inside the app data folder"

/** 내보내기 실패의 번역 키 — 관리 폴더 안 같은 이름 / 앱 데이터 폴더 / 그 밖의 잘못된 경로 / 나머지 오류 코드 */
export function exportErrorKey(e: unknown): string {
  if (!isCommandError(e) || e.code !== "invalid_input") return errorKey(e)
  if (e.message === EXISTS_IN_MANAGED) return "ai.subtitle.export.existsManaged"
  if (e.message === IN_APP_DATA) return "ai.subtitle.export.inAppData"
  return "ai.subtitle.export.failed"
}

const FORMATS: SubtitleExportFormat[] = ["srt", "vtt"]

/**
 * 자막 내보내기 — 형식(SRT/WebVTT)을 고르면 OS 저장 대화상자로 경로를 받고 코어가 그 위치에 쓴다. 취소하면 아무것도 호출하지 않는다.
 * 관리 폴더 안에 저장하면 "다음 스캔부터 자막 파일로 함께 표시" 안내. 거부 사유(관리 폴더 안 같은 이름 / 앱 데이터 폴더 / 그 밖의 잘못된 경로)는 각각 다른 문구로 알린다.
 */
export function SubtitleExportMenu({ assetId, language }: { assetId: number; language: string | null }) {
  const { t } = useTranslation()
  const api = useApi()
  const fileName = useAssetDetail(assetId).data?.fileName ?? `${assetId}`

  const run = async (format: SubtitleExportFormat) => {
    const name = defaultSubtitleName(fileName, language, format)
    try {
      const path = await api.pickSaveFile(name, [{ name: t("ai.subtitle.export.filterName", { format: t(`ai.subtitle.export.${format}`) }), extensions: [format] }])
      if (path === null) return
      const result = await api.exportSubtitle(assetId, format, path)
      toast.success(t(result.insideManagedFolder ? "ai.subtitle.export.doneManaged" : "ai.subtitle.export.done"))
    } catch (e) {
      toast.error(t(exportErrorKey(e)))
    }
  }

  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button size="xs" variant="outline">
          <Download aria-hidden="true" />
          {t("ai.subtitle.export.button")}
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        {FORMATS.map((f) => (
          <DropdownMenuItem key={f} onSelect={() => void run(f)}>
            {t(`ai.subtitle.export.${f}`)}
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  )
}
