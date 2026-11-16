// The history in a bottom sheet: every change applied since Activate, newest first, live. Each one is
// a revision; the list of them is the appliance's activity log, and there is no other.
//
// It shows what the `revisions` topic sends: the newest hundred, and each new one as it is made.
import { useLive } from '../api/live'
import type { SheetProps } from '../daily/sheets'
import { BottomSheet } from '../ui/BottomSheet'
import { RevisionRow } from './RevisionRow'

export function HistorySheet({ open, onClose }: SheetProps) {
  return (
    <BottomSheet open={open} onClose={onClose} label="History">
      <div className="flex items-center gap-3">
        <span className="text-4xl" aria-hidden="true">🕘</span>
        <h2 className="min-w-0 flex-1 truncate px-3 text-xl font-semibold">History</h2>
      </div>
      <Revisions />
    </BottomSheet>
  )
}

/** The revisions, newest first: a new one arrives at the end of the topic's items, so they are put in order here. */
function Revisions() {
  const revisions = useLive('revisions')
  if (!revisions) return null
  const newestFirst = [...revisions].sort((a, b) => Number(b.id) - Number(a.id))
  return (
    <ol className="mt-4 divide-y divide-slate-100 rounded-2xl bg-white px-4 py-1 shadow-sm">
      {newestFirst.map((r) => <RevisionRow key={r.id} revision={r} />)}
    </ol>
  )
}
