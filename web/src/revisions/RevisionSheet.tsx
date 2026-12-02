// One revision in a bottom sheet, opened from its row in the history: what changed as its head, when
// and who under it, and in its action bar, Roll back to it.
//
// A rollback returns the appliance to how it was right after this revision, as a new revision of its
// own. It is a risky change: it reverts in 90 seconds unless a signed-in page confirms it, which every
// one does by itself once it reaches the appliance under the new state (confirm/confirm.ts). While
// another change is pending, the rollback joins its confirm window. Rolling back leaves the sheet, and
// the history under it shows the rollback at its top; a rollback the appliance refuses (with no
// hardware to hand it to, say) shows why.
//
// When the router is already set up as at this revision (the appliance says so, `same_as_now`: a
// later change was undone by hand, say), a rollback would change nothing, so it is ruled out: Roll
// back is grayed out with the reason as its tooltip and accessible description, and the sheet says
// the reason in place of what a rollback does, so it reads the same on a phone, with no hover.
import { api } from '../api/client'
import { useLive } from '../api/live'
import type { SheetProps } from '../daily/sheets'
import type { Action } from '../ui/ActionBar'
import { BottomSheet } from '../ui/BottomSheet'
import { refuse } from '../ui/Refusal'
import { madeWhenBy } from './RevisionRow'

/** Why Roll back is ruled out, in the words the appliance refuses it with. */
const ALREADY = 'Nothing would change: the router is already set up as at this revision.'

async function rollBack(id: string) {
  const { error } = await api.POST('/api/v1/revisions/{id}/rollback', { params: { path: { id } } })
  if (error) refuse(error.message)
}

export function RevisionSheet({ id, open, onClose }: SheetProps & { id: string }) {
  const revision = useLive('revisions')?.find((r) => r.id === id)
  if (!revision) return null
  const ruledOut = revision.status.same_as_now ? ALREADY : undefined
  const action: Action = { label: `Roll back to revision ${id}`, primary: true, leaves: true, ruledOut, onClick: () => void rollBack(id) }
  return (
    <BottomSheet open={open} onClose={onClose} label={`Revision ${id}`} actions={[action]}>
      <div className="flex items-center gap-3">
        <span className="text-4xl" aria-hidden="true">🕘</span>
        <div className="min-w-0">
          <h2 className="text-xl font-semibold break-words">{revision.status.summary}</h2>
          <p className="text-xs text-slate-500">{madeWhenBy(revision)}</p>
        </div>
      </div>
      <p className="mt-4 px-1 text-sm text-slate-600">{ruledOut ?? 'Everything set since then goes back to how it was right after this change.'}</p>
    </BottomSheet>
  )
}
