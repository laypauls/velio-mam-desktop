import type { TFunction } from "i18next"

/** 이름이 없는 인물의 표시 이름 */
export function personName(t: TFunction, name: string | null): string {
  return name !== null && name.trim() !== "" ? name : t("people.unnamed")
}
