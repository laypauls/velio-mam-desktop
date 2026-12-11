import { StructMergeDialog } from "./StructMergeDialog"
import { StructMergesDialog } from "./StructMergesDialog"
import { StructMoveDialog } from "./StructMoveDialog"

/** 구성 보기의 이동·합치기 Dialog 모음 — 열림 상태는 `useStructUiStore`. AppShell 에 한 번만 둔다. */
export function StructDialogs() {
  return (
    <>
      <StructMoveDialog />
      <StructMergeDialog />
      <StructMergesDialog />
    </>
  )
}
