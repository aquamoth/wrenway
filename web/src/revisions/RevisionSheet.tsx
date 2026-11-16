// One revision in a bottom sheet, opened from its row in the history: what changed, when and who, and
// in its action bar, Roll back to it.
//
// A rollback returns the appliance to how it was right after this revision, as a new revision of its
// own. It is a risky change: it reverts in 90 seconds unless this page confirms it, which it does by
// itself once it reaches the appliance again under the new state (confirm/confirm.ts). Rolling back
// leaves the sheet, and the history under it shows the rollback at its top.
import { api } from '../api/client'
import { useLive } from '../api/live'
import { confirmWhenReconnected } from '../confirm/confirm'
import type { SheetProps } from '../daily/sheets'
import { BottomSheet } from '../ui/BottomSheet'
import { madeWhenBy } from './RevisionRow'

async function rollBack(id: string) {
  const { data } = await api.POST('/api/v1/revisions/{id}/rollback', { params: { path: { id } } })
  if (data) await confirmWhenReconnected(data.id)
}

export function RevisionSheet({ id, open, onClose }: SheetProps & { id: string }) {
  const revision = useLive('revisions')?.find((r) => r.id === id)
  if (!revision) return null
  const label = `Revision ${id}`
  return (
    <BottomSheet open={open} onClose={onClose} label={label} actions={[{ label: `Roll back to revision ${id}`, primary: true, leaves: true, onClick: () => void rollBack(id) }]}>
      <div className="flex items-center gap-3">
        <span className="text-4xl" aria-hidden="true">🕘</span>
        <h2 className="text-xl font-semibold">{label}</h2>
      </div>
      <p className="mt-4 rounded-2xl bg-white p-4 shadow-sm">
        <span className="block font-medium break-words">{revision.status.summary}</span>
        <span className="block text-xs text-slate-500">{madeWhenBy(revision)}</span>
      </p>
      <p className="mt-4 px-1 text-sm text-slate-600">Everything set since then goes back to how it was right after this change.</p>
    </BottomSheet>
  )
}
