import { WindowControls } from "@/components/shell/WindowControls"
import { SceneFilterPopover } from "./SceneFilterPopover"
import { SceneSearchBox } from "./SceneSearchBox"

/** 장면 검색 화면의 상단 바 — 라이브러리 TopBar 와 같은 자리·높이(제목 표시줄 겸용: 빈 곳을 끌면 창이 움직인다). */
export function ScenesTopBar() {
  return (
    <header data-testid="scenes-topbar" data-tauri-drag-region className="@container relative h-(--chrome-h) shrink-0 border-b border-border">
      <div data-tauri-drag-region className="flex h-full items-center gap-2 pl-3">
        <SceneSearchBox />
        <SceneFilterPopover />
        <div data-tauri-drag-region className="h-full min-w-4 flex-1" />
        <WindowControls />
      </div>
    </header>
  )
}
