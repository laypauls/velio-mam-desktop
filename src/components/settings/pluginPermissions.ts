import { useTranslation } from "react-i18next"
import type { PluginPermission } from "@/lib/ipc-plugin"

/** 권한 → 번역 키. Record 라 권한이 추가되면 typecheck 가 여기 빠진 것을 잡는다. */
const PERMISSION_KEY: Record<PluginPermission, string> = {
  "asset.read.metadata": "settings.plugins.permission.assetReadMetadata",
  "asset.read.derived": "settings.plugins.permission.assetReadDerived",
  "kv.read": "settings.plugins.permission.kvRead",
  "kv.write": "settings.plugins.permission.kvWrite",
  "tag.write": "settings.plugins.permission.tagWrite",
  "export.write": "settings.plugins.permission.exportWrite",
  "asset.read.location": "settings.plugins.permission.assetReadLocation",
  "meta.tmdb": "settings.plugins.permission.metaTmdb",
}

/** 동의 창 "제공되지 않는 권한" 문구 — `meta.tmdb` 를 요청하면 네트워크 조회를 앱이 대신 한다는 변형을 쓴다 */
export function useNotProvidedText(permissions: readonly PluginPermission[]): string {
  const { t } = useTranslation()
  return t(permissions.includes("meta.tmdb") ? "settings.plugins.consent.notProvidedTmdb" : "settings.plugins.consent.notProvided")
}

/** 권한 Dialog 에서 허용하는 권한 — `meta.tmdb` 는 TMDB 동의로만 허용되므로 제외한다 */
export function dialogPermissions(permissions: readonly PluginPermission[]): PluginPermission[] {
  return permissions.filter((p) => p !== "meta.tmdb")
}

/** 권한을 사용자 말(번역)로 바꾸는 함수 */
export function usePermissionLabel(): (permission: PluginPermission) => string {
  const { t } = useTranslation()
  return (permission) => t(PERMISSION_KEY[permission])
}
