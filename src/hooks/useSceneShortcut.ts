import { useEffect, useRef } from "react"
import { SCENE_SEARCH_INPUT_ID } from "@/components/scenes/SceneSearchBox"
import { OPEN_LAYER } from "@/lib/openLayer"
import { SCENE_SHORTCUT, matchesShortcut } from "@/lib/shortcut"
import { useProtectStore } from "@/stores"
import { useViewStore } from "@/stores/view"
import { useSettings } from "./useSettings"

/** 장면 검색 입력에 포커스한다 — 화면이 막 전환됐으면 마운트 뒤에 */
function focusSceneSearch() {
  const focus = () => document.getElementById(SCENE_SEARCH_INPUT_ID)?.focus()
  if (document.getElementById(SCENE_SEARCH_INPUT_ID)) focus()
  else window.setTimeout(focus, 0)
}

/**
 * 장면 검색 단축키(Ctrl+Shift+F) — 장면 검색 화면으로 전환(설정이 열려 있으면 닫고)하고 검색 입력에 포커스한다.
 * 열린 대화상자·메뉴가 있거나 단축키 입력칸(`data-shortcut-capture`)에 포커스가 있으면 무시한다.
 * 사용자가 같은 조합을 숨기기·플레이어 닫기 단축키로 이미 저장했다면 그쪽이 이긴다(저장 단축키에 양보).
 * window 캡처 단계 — 숨기기 단축키(`useHideShortcut`)보다 나중에 등록되므로, 그쪽이 처리한 키(`defaultPrevented`)는 건너뛴다.
 */
export function useSceneShortcut() {
  const settings = useSettings().data
  const live = useRef({ hide: null as string | null, close: null as string | null })
  live.current = { hide: settings?.hideShortcut ?? null, close: settings?.closeViewerShortcut ?? null }
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.defaultPrevented || !matchesShortcut(e, SCENE_SHORTCUT)) return
      if (matchesShortcut(e, live.current.hide) || matchesShortcut(e, live.current.close)) return
      if (document.querySelector(OPEN_LAYER)) return
      if (e.target instanceof HTMLElement && e.target.closest("[data-shortcut-capture]")) return
      e.preventDefault()
      if (e.repeat) return
      if (useProtectStore.getState().settingsOpen) useProtectStore.getState().closeSettings()
      useViewStore.getState().setScreen("scenes")
      focusSceneSearch()
    }
    window.addEventListener("keydown", onKeyDown, true)
    return () => window.removeEventListener("keydown", onKeyDown, true)
  }, [])
}
