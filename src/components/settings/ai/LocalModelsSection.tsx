import { useTranslation } from "react-i18next"
import { useFacesStatus } from "@/hooks/useFaces"
import { FacesModels } from "../faces/FacesModels"
import { useFacesSettings } from "../faces/useFacesSettings"
import { LocalModelsList } from "./LocalModelsList"

/**
 * 설정 > 로컬 AI·검색 > 로컬 모델: 의미 검색·자막·유사 미디어 모델 목록 + (얼굴 인식을 켠 경우) 얼굴 인식 모델을 한 제목 아래에 둔다.
 * 두 목록의 로직(다운로드·다시 받기)은 각자 그대로다.
 */
export function LocalModelsSection() {
  const { t } = useTranslation()
  const status = useFacesStatus()
  const { retry } = useFacesSettings()
  const faces = status.data
  return (
    <div className="flex flex-col gap-3">
      <LocalModelsList />
      {faces?.enabled && (
        <div className="flex flex-col gap-1.5">
          <p className="text-xs text-muted-foreground">{t("faces.settings.models")}</p>
          <FacesModels models={[faces.detector, faces.embedder]} onRetry={() => retry.mutate()} retrying={retry.isPending} />
        </div>
      )}
    </div>
  )
}
