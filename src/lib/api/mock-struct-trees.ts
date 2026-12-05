import type { StructNodeSel } from "@/lib/ipc-contract-plugin"
import type { Rec } from "./mock-data"

/** 구성 보기 mock 의 정의 데이터 — TV·영화 두 트리. 합성 자산을 id 로 결정적으로 배치한다. */

export interface MockNode {
  id: number
  title: string
  parent: number | null
  depth: number
}

/** 자산의 원래 배치 */
export interface MockPlace {
  node: StructNodeSel
  suggestion?: number[]
}

export interface MockTree {
  providerId: string
  title: string
  maxDepth: number
  nodes: MockNode[]
  /** 처음부터 합쳐져 있는 노드 (from → to) */
  merges: [number, number][]
  /** manifest `excludeClassifiedBy` — 같은 플러그인의 다른 구성 id */
  excludeClassifiedBy: string[]
  /** 자산 → 원래 분류 (null = 처리됐지만 구성 밖) — 처리 대상이 아니면 undefined */
  place: (r: Rec) => MockPlace | undefined
  /** 카드 보조 표시 */
  label: (r: Rec) => string
}

const n = (id: number, title: string, parent: number | null, depth: number): MockNode => ({ id, title, parent, depth })

/** 편이 1개뿐인 영화 노드 3종(movies minMembers 1 — 1단 노드로 보인다) — 정렬 순서(대소문자 무시)를 시험하려고 라틴·한글을 섞는다 */
const SINGLE_TITLES = ["Zebra", "가을 동화", "Baksoo"] as const

export const TREES: MockTree[] = [
  {
    providerId: "tv",
    title: "TV 시리즈",
    maxDepth: 2,
    nodes: [
      n(1, "브레이킹 배드", null, 1),
      n(2, "시즌 1", 1, 2),
      n(3, "시즌 2", 1, 2),
      n(4, "나의 아저씨", null, 1),
      n(5, "오징어 게임", null, 1),
      n(6, "Squid Game", null, 1),
    ],
    merges: [[6, 5]],
    excludeClassifiedBy: ["movies"],
    place: (r) => {
      if (r.type !== "video" || r.id % 5 !== 0) return undefined
      const b = Math.floor(r.id / 5) % 12
      if (b <= 3) return { node: 2 }
      if (b <= 5) return { node: 3 }
      if (b <= 7) return { node: 4 }
      if (b === 8) return { node: 5 }
      if (b === 9) return { node: 6 }
      if (b === 10) return { node: "review", suggestion: [1, 2] }
      return { node: "unclassified" }
    },
    label: (r) => `${(Math.floor(r.id / 5) % 24) + 1}화`,
  },
  {
    providerId: "movies",
    title: "영화 시리즈",
    maxDepth: 1,
    nodes: [n(10, "매트릭스", null, 1), n(11, "반지의 제왕", null, 1), n(12, SINGLE_TITLES[0], null, 1), n(13, SINGLE_TITLES[1], null, 1), n(14, SINGLE_TITLES[2], null, 1)],
    merges: [],
    excludeClassifiedBy: ["tv"],
    place: (r) => {
      if (r.type !== "video" || r.id % 11 !== 0) return undefined
      const b = Math.floor(r.id / 11) % 8
      if (b <= 2) return { node: 10 }
      if (b <= 4) return { node: 11 }
      if (b === 5) return { node: "review", suggestion: [10] }
      if (b === 6) return { node: 12 + (Math.floor(r.id / 88) % SINGLE_TITLES.length) }
      return { node: "unclassified" }
    },
    label: (r) => `${(Math.floor(r.id / 11) % 3) + 1}편`,
  },
]
