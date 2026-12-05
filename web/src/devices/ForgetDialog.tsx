// What Forget this device, Forget this switch and Forget this access point open in the item's sheet
// (#178): a confirmation dialog over the sheet, "Forget hall-switch?", with what happens next
// (./forget.ts), Cancel, and a red Forget. Forget dismisses the sheet, and forgets the item once the
// sheet has slid away: it goes from every list, and History's Roll back brings it back.
import { api } from '../api/client'
import { write } from '../api/write'
import { dismissThen } from '../ui/BottomSheet'
import { ConfirmDialog } from '../ui/ConfirmDialog'
import { forgetQuestion, type ForgetKind } from './forget'

export function ForgetDialog({ kind, id, name, open, onCancel, onCloseSheet }: {
  kind: ForgetKind
  id: string
  name: string
  open: boolean
  onCancel: () => void
  /** Dismisses the sheet Forget is in. */
  onCloseSheet: () => void
}) {
  const { title, text } = forgetQuestion(kind, name)
  const path = { params: { path: { id } } }
  const forget = () => (kind === 'device' ? write(api.DELETE('/api/v1/devices/{id}', path)) : write(api.DELETE('/api/v1/infrastructure/{id}', path)))
  return (
    <ConfirmDialog open={open} title={title} action="Forget" onConfirm={() => dismissThen(onCloseSheet, forget)} onCancel={onCancel}>
      <p>{text}</p>
    </ConfirmDialog>
  )
}
