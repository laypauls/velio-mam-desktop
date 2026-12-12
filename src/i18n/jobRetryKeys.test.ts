// Categories: Validation (T-ui-jobretry-10)
import { describe, expect, it } from "vitest"
import de from "../../src-tauri/locales/de.json"
import en from "../../src-tauri/locales/en.json"
import es from "../../src-tauri/locales/es.json"
import fr from "../../src-tauri/locales/fr.json"
import ja from "../../src-tauri/locales/ja.json"
import ko from "./locales/ko.json"

const KEYS = [
  "status.errors", "status.detail.action", "status.kind.index", "status.detail.retryKind", "status.detail.retryAll",
  "status.detail.retried", "status.detail.retriedNone", "status.detail.retriedPaused",
  "detail.processingFailure.title.meta", "detail.processingFailure.title.thumb", "detail.processingFailure.title.hash",
  "detail.processingFailure.reason", "detail.processingFailure.retry", "detail.processingFailure.retried",
  ...["tool_missing", "timeout", "unreadable", "corrupt", "too_large", "unsupported", "encode_failed", "other"].map((c) => `processingError.${c}`),
]

function lookup(root: unknown, key: string): unknown {
  let node = root
  for (const part of key.split(".")) {
    if (typeof node !== "object" || node === null) return undefined
    node = (node as Record<string, unknown>)[part]
  }
  return node
}

describe("failed-job retry locale keys", () => {
  it.each([["ko", ko], ["en", en], ["de", de], ["es", es], ["fr", fr], ["ja", ja]])(
    "T-ui-jobretry-10 [Validation] %s has every new key as a non-empty string",
    (_name, locale) => {
      const missing = KEYS.filter((k) => {
        const v = lookup(locale, k)
        return typeof v !== "string" || v.length === 0
      })
      expect(missing).toEqual([])
    },
  )
})
