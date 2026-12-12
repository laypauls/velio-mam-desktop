import { Separator } from "@/components/ui/separator"
import type { Settings } from "@/lib/ipc-contract"
import { FacesSection } from "./faces/FacesSection"
import { AiCtlGate } from "./ai/AiCtlGate"
import { LocalModelsSection } from "./ai/LocalModelsSection"
import { LocalSection } from "./ai/LocalSection"
import { SceneExtractSection } from "./ai/SceneExtractSection"
import { SimilarSection } from "./ai/SimilarSection"

/**
 * 설정 > 로컬 AI·검색 페이지 — 의미 검색·자막 / 장면전환점 추출 / 얼굴 인식·인물 / 유사 미디어 / 로컬 모델.
 * 모두 이 PC 에서 처리하며 외부 전송 동의와 무관하다.
 */
export function AiLocalTab({ settings }: { settings: Settings }) {
  return (
    <AiCtlGate>
      {(ctl) => (
        <div className="flex flex-col gap-4">
          <LocalSection ctl={ctl} />
          <Separator />
          <SceneExtractSection settings={settings} />
          <Separator />
          <FacesSection />
          <Separator />
          <SimilarSection />
          <Separator />
          <LocalModelsSection />
        </div>
      )}
    </AiCtlGate>
  )
}
