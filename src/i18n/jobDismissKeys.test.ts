// Categories: Validation (T-ui-dismiss-07)
import { describe, expect, it } from "vitest"
import de from "../../src-tauri/locales/de.json"
import en from "../../src-tauri/locales/en.json"
import es from "../../src-tauri/locales/es.json"
import fr from "../../src-tauri/locales/fr.json"
import ja from "../../src-tauri/locales/ja.json"
import ko from "./locales/ko.json"

const CANCEL = ["title", "description", "hashWarning", "confirm", "done", "doneNone"].map((k) => `status.detail.cancel.${k}`)
const FAILED = [
  "title", "description", "list", "colFile", "colCause", "colTime", "select", "unknownFile", "offline", "emptyTitle", "emptyDescription",
  "loadError", "selected", "retrySelected", "dismissSelected", "dismissAll", "dismissTitleSelected", "dismissTitleAll", "dismissDescription",
  "dismissConfirm", "dismissed", "dismissedSkipped", "retrySkipped",
].map((k) => `status.detail.failedList.${k}`)
const KEYS = [
  "status.detail.deletePending", "status.detail.viewFailed", ...CANCEL, ...FAILED,
  "detail.processingFailure.cancelled.title", "detail.processingFailure.cancelled.body", "detail.processingFailure.cancelled.retry",
  "ai.error.user_cancelled", "ai.error.user_dismissed",
]

function lookup(root: unknown, key: string): unknown {
  let node = root
  for (const part of key.split(".")) {
    if (typeof node !== "object" || node === null) return undefined
    node = (node as Record<string, unknown>)[part]
  }
  return node
}

describe("failed-job dismiss locale keys", () => {
  it.each([["ko", ko], ["en", en], ["de", de], ["es", es], ["fr", fr], ["ja", ja]])(
    "T-ui-dismiss-07 [Validation] %s has every stage-5 key as a non-empty string",
    (_name, locale) => {
      const missing = KEYS.filter((k) => {
        const v = lookup(locale, k)
        return typeof v !== "string" || v.length === 0
      })
      expect(missing).toEqual([])
    },
  )
})
