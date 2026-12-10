// What Delete group opens in the sheet of a group the owner created (#222): a confirmation dialog over
// the sheet, "Delete Kids?", with where its devices go, one choice per other group, Untrusted chosen
// until changed, Cancel, and a red Delete. Delete dismisses the sheet, and deletes the group once the
// sheet has slid away, moving its devices to the chosen group in the same change; History's Roll back
// brings it back.
import { useState } from 'react'
import { api } from '../api/client'
import { write } from '../api/write'
import { dismissThen } from '../ui/BottomSheet'
import { ConfirmDialog } from '../ui/ConfirmDialog'
import { cx } from '../ui/cx'
import { useGroups } from './live'
import { lookOf } from './look'

export function DeleteGroupDialog({ id, name, open, onCancel, onCloseSheet }: {
  id: string
  name: string
  open: boolean
  onCancel: () => void
  /** Dismisses the sheet Delete group is in. */
  onCloseSheet: () => void
}) {
  const others = useGroups()?.filter((g) => g.id !== id)
  const [to, setTo] = useState('untrusted')
  const remove = () => write(api.DELETE('/api/v1/groups/{id}', { params: { path: { id }, query: { devices_to: to } } }))
  return (
    <ConfirmDialog open={open} title={`Delete ${name}?`} action="Delete" onConfirm={() => dismissThen(onCloseSheet, remove)} onCancel={onCancel}>
      <p>Its devices move to:</p>
      <div role="radiogroup" aria-label="Its devices move to" className="mt-3 grid grid-cols-2 gap-2">
        {others?.map((g) => (
          <button
            key={g.id}
            type="button"
            role="radio"
            aria-checked={g.id === to}
            onClick={() => setTo(g.id)}
            className={cx(
              'flex min-h-12 items-center gap-2 rounded-xl bg-white px-3 text-left font-semibold text-slate-900 shadow-sm ring-2',
              g.id === to ? 'text-blue-700 ring-blue-600' : 'ring-slate-200',
            )}
          >
            <span className="text-xl" aria-hidden="true">{lookOf(g.id).icon}</span>
            <span className="min-w-0 truncate">{g.spec.name}</span>
          </button>
        ))}
      </div>
    </ConfirmDialog>
  )
}
