import { ChevronLeft, ChevronRight, Film, Loader2 } from "lucide-react"
import { useTranslation } from "react-i18next"
import { Button } from "@/components/ui/button"
import { sceneIndexAt } from "./sceneLayer"
import type { SceneUi } from "./useSceneController"

/**
 * 시간 알약 안의 장면 이동 — `[‹] 장면 N [›]`. 컷이 없으면 그리지 않는다. N 은 지금 위치가 속한 장면 번호.
 * ‹ › 는 `Ctrl+←/→` 와 같은 이동이고 장면 표시가 꺼져 있어도 동작한다. 앞/뒤에 컷이 없으면 비활성.
 */
export function SceneNav({ ui, currentMs }: { ui: SceneUi; currentMs: number }) {
  const { t } = useTranslation()
  const count = ui.cuts.length
  if (count === 0) return null
  const n = sceneIndexAt(ui.cuts, currentMs)
  return (
    <span role="group" aria-label={t("scene.currentLabel", { n, count: count + 1 })} className="flex items-center">
      <Button size="icon-xs" variant="ghost" className="rounded-full" aria-label={t("scene.prev")} title={t("viewer.withKey", { label: t("scene.prev"), key: "Ctrl+←" })} disabled={!ui.canMovePrev} onClick={() => ui.move(-1)}>
        <ChevronLeft aria-hidden="true" />
      </Button>
      <span className="px-0.5 text-xs break-keep text-muted-foreground tabular-nums @max-md:sr-only">{t("scene.current", { n })}</span>
      <Button size="icon-xs" variant="ghost" className="rounded-full" aria-label={t("scene.next")} title={t("viewer.withKey", { label: t("scene.next"), key: "Ctrl+→" })} disabled={!ui.canMoveNext} onClick={() => ui.move(1)}>
        <ChevronRight aria-hidden="true" />
      </Button>
    </span>
  )
}

/**
 * 컨트롤 바의 장면 추출 상태 칩 (필름 아이콘) — 장면 표시 토글은 ⚙ 메뉴, 이전/다음은 시간 알약(`SceneNav`)으로 옮겼다.
 * 추출 전/사용자 컷만 있음: 작은 "장면 추출" 칩 / 대기·실행 중: 비활성 스피너 칩(aria-busy) / 실패: 경고색 "장면 다시 시도"(사유 툴팁).
 * 지원하지 않는 영상(스트림 없음 등)은 추출 버튼을 보이지 않는다. 좁은 컨테이너에서는 글자를 접근성 전용으로 줄이고 아이콘+툴팁만 남긴다.
 */
export function SceneControls({ ui }: { ui: SceneUi }) {
  const { t } = useTranslation()
  const label = (text: string) => <span className="@max-lg:sr-only">{text}</span>
  if (!ui.extractButton || (ui.state !== "pending" && !ui.canExtract && ui.state !== "failed")) return null
  return (
    <div className="flex items-center gap-1">
      {ui.state === "pending" && (
        <Button size="xs" variant="ghost" disabled aria-busy="true">
          <Loader2 aria-hidden="true" className="animate-spin" />
          {label(t("scene.extracting"))}
        </Button>
      )}
      {ui.canExtract && (
        <Button size="xs" variant="outline" title={t("scene.extractHint")} onClick={ui.extract}>
          <Film aria-hidden="true" />
          {label(t("scene.extract"))}
        </Button>
      )}
      {ui.state === "failed" && (
        <Button size="xs" variant="destructive" title={ui.error !== null ? t(`scene.failure.${ui.error}`) : t("scene.retry")} onClick={ui.extract}>
          <Film aria-hidden="true" />
          {label(t("scene.retry"))}
        </Button>
      )}
    </div>
  )
}
