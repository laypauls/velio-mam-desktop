import { useSettings, useUpdateSettings } from "@/hooks/useSettings"

/** 컨트롤 오버레이 배치 설정(`playerControlsOverlay`) — 컨트롤 바는 영상일 때만 실제로 적용하고, 켜기/끄기는 ⚙ 메뉴가 맡는다 */
export interface ControlsOverlay {
  enabled: boolean
  set: (enabled: boolean) => void
}

/** 설정 값을 읽고 저장한다 — 설정을 아직 받지 못했으면 꺼짐(고정 배치)으로 본다 */
export function useControlsOverlay(): ControlsOverlay {
  const settings = useSettings()
  const { mutate } = useUpdateSettings({ silent: true })
  return { enabled: settings.data?.playerControlsOverlay === true, set: (playerControlsOverlay) => mutate({ playerControlsOverlay }) }
}
