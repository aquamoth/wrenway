// What Forget this device opens in the device's sheet (#178): a confirmation dialog over the sheet,
// "Forget tablet?", with what happens next (./forget.ts), Cancel, and a red Forget. Forget dismisses
// the sheet, and forgets the device once the sheet has slid away: it goes from every list, and
// History's Roll back brings it back.
import { api } from '../api/client'
import { write } from '../api/write'
import { dismissThen } from '../ui/BottomSheet'
import { ConfirmDialog } from '../ui/ConfirmDialog'
import { forgetQuestion } from './forget'

export function ForgetDialog({ id, name, open, onCancel, onCloseSheet }: {
  id: string
  name: string
  open: boolean
  onCancel: () => void
  /** Dismisses the sheet Forget is in. */
  onCloseSheet: () => void
}) {
  const { title, text } = forgetQuestion(name)
  const forget = () => write(api.DELETE('/api/v1/devices/{id}', { params: { path: { id } } }))
  return (
    <ConfirmDialog open={open} title={title} action="Forget" onConfirm={() => dismissThen(onCloseSheet, forget)} onCancel={onCancel}>
      <p>{text}</p>
    </ConfirmDialog>
  )
}
