import { useTranslation } from "react-i18next"
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import type { PersonRow } from "@/lib/ipc-contract-faces"
import { PersonNameField } from "./PersonNameField"

interface Props {
  person: PersonRow | null
  onOpenChange: (open: boolean) => void
}

/** 인물 이름 지정 — 사이드 패널 메뉴의 "이름 지정" */
export function PersonNameDialog({ person, onOpenChange }: Props) {
  const { t } = useTranslation()
  return (
    <Dialog open={person !== null} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>{t("people.name.title")}</DialogTitle>
          <DialogDescription className="break-keep">{t("people.name.description")}</DialogDescription>
        </DialogHeader>
        {person !== null && <PersonNameField personId={person.personId} name={person.name} onSaved={() => onOpenChange(false)} />}
      </DialogContent>
    </Dialog>
  )
}
