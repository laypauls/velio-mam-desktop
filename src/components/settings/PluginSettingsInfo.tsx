import { Check, Info, KeyRound, RotateCw, TriangleAlert } from "lucide-react"
import type { ReactNode } from "react"
import { useTranslation } from "react-i18next"
import { Button } from "@/components/ui/button"
import type { PluginSettingsIssue, PluginSettingsStatus } from "@/lib/ipc-plugin"

const quoteList = (keys: string[]) => keys.map((k) => `"${k}"`).join(", ")

/** 오류 종류별 문구 키 — 줄 번호가 있는 문법 오류만 줄을 포함한다(줄 없는 문법 오류는 읽기 오류 문구로) */
function issueKey(issue: PluginSettingsIssue): string {
  switch (issue.kind) {
    case "syntax":
      return issue.line !== null ? "errorSyntax" : "errorUnreadable"
    case "tooLarge":
      return "errorTooLarge"
    case "notObject":
      return "errorNotObject"
    case "notUtf8":
      return "errorNotUtf8"
    case "unreadable":
      return "errorUnreadable"
  }
}

function StatusLine({ children }: { children: ReactNode }) {
  return (
    <p role="status" className="flex flex-wrap items-center gap-x-1.5 gap-y-1 text-xs break-keep text-muted-foreground">
      <Info aria-hidden="true" className="size-3.5 shrink-0" />
      {children}
    </p>
  )
}

/**
 * 플러그인 카드의 설정 파일 영역 — 경로·없음 안내·오류·"설정이 바뀌었습니다"·알 수 없는 항목·형식 불일치·비밀 항목 상태(값 없음).
 * 설정 파일을 선언하지 않았거나 상태를 아직 받지 못했으면 아무것도 그리지 않는다.
 */
export function PluginSettingsInfo({
  status,
  canRunAll,
  runningAll,
  onRunAll,
}: {
  status: PluginSettingsStatus | undefined
  canRunAll: boolean
  runningAll: boolean
  onRunAll: () => void
}) {
  const { t } = useTranslation()
  if (status?.declared !== true) return null
  const secretNames = Object.keys(status.secrets).sort()
  return (
    <div className="flex flex-col gap-1.5">
      {status.path !== null && <p className="text-xs break-all text-muted-foreground">{t("settings.plugins.settingsFile.path", { path: status.path })}</p>}
      {!status.exists && <p className="text-xs break-keep text-muted-foreground">{t("settings.plugins.settingsFile.notCreated")}</p>}
      {status.error !== null && (
        <p role="alert" className="flex items-start gap-1.5 text-xs break-keep text-destructive">
          <TriangleAlert aria-hidden="true" className="mt-0.5 size-3.5 shrink-0" />
          {t(`settings.plugins.settingsFile.${issueKey(status.error)}`, { line: status.error.line ?? 0 })}
        </p>
      )}
      {status.changedSinceLastRun && (
        <StatusLine>
          {t("settings.plugins.settingsFile.changed")}
          <Button size="xs" variant="outline" disabled={!canRunAll || runningAll} onClick={onRunAll}>
            <RotateCw aria-hidden="true" />
            {t("settings.plugins.settingsFile.runAgain")}
          </Button>
        </StatusLine>
      )}
      {status.unknownKeys.length > 0 && (
        <StatusLine>{t("settings.plugins.settingsFile.unknownKeys", { count: status.unknownKeys.length, list: quoteList(status.unknownKeys) })}</StatusLine>
      )}
      {status.invalidKeys.length > 0 && <StatusLine>{t("settings.plugins.settingsFile.invalidKeys", { list: status.invalidKeys.join(", ") })}</StatusLine>}
      {secretNames.length > 0 && (
        <div className="flex flex-col gap-0.5 text-xs break-keep">
          <p className="flex flex-wrap items-center gap-x-2 gap-y-1">
            <KeyRound aria-hidden="true" className="size-3.5 shrink-0" />
            <span className="font-medium">{t("settings.plugins.settingsFile.secretsLabel")}</span>
            {secretNames.map((key) => (
              <span key={key} className="inline-flex items-center gap-1 text-muted-foreground">
                {status.secrets[key] === "set" && <Check aria-hidden="true" className="size-3.5 shrink-0" />}
                {t(status.secrets[key] === "set" ? "settings.plugins.settingsFile.secretSet" : "settings.plugins.settingsFile.secretEmpty", { key })}
              </span>
            ))}
          </p>
          <p className="text-muted-foreground">{t("settings.plugins.settingsFile.plaintextNote")}</p>
        </div>
      )}
    </div>
  )
}
