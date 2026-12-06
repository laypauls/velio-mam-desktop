import * as ipc from "@/lib/ipc-plugin"
import type { StructApi } from "@/lib/ipc-contract-plugin"

/** 구성 보기 command 구현 — `ipc-plugin.ts` 래퍼에 그대로 위임한다(command 이름은 한 곳에서만 쓴다). */
export function createTauriStruct(): StructApi {
  return {
    structTrees: (...a) => ipc.structTrees(...a),
    structChildren: (...a) => ipc.structChildren(...a),
    structNodePath: (...a) => ipc.structNodePath(...a),
    structFindNodes: (...a) => ipc.structFindNodes(...a),
    structAssetInfo: (...a) => ipc.structAssetInfo(...a),
    structMoveAsset: (...a) => ipc.structMoveAsset(...a),
    structAcceptSuggestion: (...a) => ipc.structAcceptSuggestion(...a),
    structMergeNode: (...a) => ipc.structMergeNode(...a),
    structUnmergeNode: (...a) => ipc.structUnmergeNode(...a),
    structNodeMerges: (...a) => ipc.structNodeMerges(...a),
    structGroupSeries: (...a) => ipc.structGroupSeries(...a),
    structGroupSeriesIndex: (...a) => ipc.structGroupSeriesIndex(...a),
    onStructChanged: (handler) => ipc.onStructChanged(handler),
  }
}
