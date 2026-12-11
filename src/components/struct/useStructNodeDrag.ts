import { useRef, useState, type DragEvent } from "react"
import { useStructUiStore } from "@/stores"

/** 구성 노드 드래그임을 알리는 MIME — 다른 드래그(파일·텍스트·갤러리 재배치)는 받지 않는다 */
export const STRUCT_NODE_MIME = "application/x-mam-struct-node"

/** 끌고 놓는 노드 — `groupId` 는 화면(사이드바 그룹 트리·시리즈 그리드)이 속한 그룹(전역 트리는 없음) */
export interface StructDragNode {
  pluginId: string
  providerId: string
  nodeId: number
  depth: number
  title: string
  groupId?: number
}

// dragover 중에는 dataTransfer 값을 읽을 수 없다 — 같은 창 안의 드래그라 모듈 변수로 끄는 노드를 기억한다
let current: StructDragNode | null = null
let lastActivity = 0

/** 지금 끌고 있는 노드(없으면 null) */
export const draggingStructNode = (): StructDragNode | null => current
/** 자동 스크롤 훅이 끝난 드래그(원본이 사라져 dragend 가 오지 않은 경우)를 정리한다 */
export function clearStructDrag(): void {
  current = null
}
/** 마지막 구성 노드 dragover/dragstart 시각(ms) */
export const structDragActivity = (): number => lastActivity
export function touchStructDrag(): void {
  lastActivity = Date.now()
}

/** 사전 판정 — 같은 구성·같은 깊이·자기 자신 아님·같은 그룹. 최종 판정(cycle·already_merged)은 서버 */
export function canDropStructNode(src: StructDragNode, dst: StructDragNode): boolean {
  return src.pluginId === dst.pluginId && src.providerId === dst.providerId && src.depth === dst.depth && src.nodeId !== dst.nodeId && src.groupId === dst.groupId
}

const isStructDrag = (e: DragEvent<HTMLElement>) => Array.from(e.dataTransfer?.types ?? []).includes(STRUCT_NODE_MIME)

/**
 * 구성 노드 한 개의 드래그·드롭 — 끌어서 다른 노드에 놓으면 합치기 Dialog 를 대상 선택된 상태로 연다(끈 노드 → 놓은 노드).
 * `node` 가 null 이면(가상 카드·로딩 칸) 끌 수도 놓을 수도 없다. 강조·반투명 상태는 이 행/카드의 로컬 상태라 트리 전체가 다시 그려지지 않는다.
 */
export function useStructNodeDrag(node: StructDragNode | null) {
  const openMerge = useStructUiStore((s) => s.openMerge)
  const [dragging, setDragging] = useState(false)
  const [over, setOver] = useState(false)
  const live = useRef(node)
  live.current = node

  const onDragStart = (e: DragEvent<HTMLElement>) => {
    const n = live.current
    if (!n) return
    current = n
    touchStructDrag()
    e.dataTransfer?.setData(STRUCT_NODE_MIME, JSON.stringify(n))
    if (e.dataTransfer) e.dataTransfer.effectAllowed = "move"
    setDragging(true)
  }
  const onDragEnd = () => {
    current = null
    setDragging(false)
    setOver(false)
  }
  const onDragOver = (e: DragEvent<HTMLElement>) => {
    const dst = live.current
    if (!dst || !current || !isStructDrag(e) || !canDropStructNode(current, dst)) return setOver(false)
    e.preventDefault() // 놓을 수 있는 자리임을 알린다
    touchStructDrag()
    if (e.dataTransfer) e.dataTransfer.dropEffect = "move"
    setOver(true)
  }
  const onDragLeave = (e: DragEvent<HTMLElement>) => {
    // 행 밖으로 나갔을 때만 (자식 사이 이동은 무시)
    if (!(e.relatedTarget instanceof Node) || !e.currentTarget.contains(e.relatedTarget)) setOver(false)
  }
  const onDrop = (e: DragEvent<HTMLElement>) => {
    const src = current
    const dst = live.current
    setOver(false)
    if (!src || !dst || !isStructDrag(e) || !canDropStructNode(src, dst)) return
    e.preventDefault()
    current = null
    openMerge({ pluginId: src.pluginId, providerId: src.providerId, nodeId: src.nodeId, title: src.title, depth: src.depth, to: { nodeId: dst.nodeId, title: dst.title } })
  }

  return {
    dragging,
    over,
    dragProps: node ? { draggable: true, onDragStart, onDragEnd, onDragOver, onDragLeave, onDrop } : {},
  }
}
