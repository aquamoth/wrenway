// The history in a bottom sheet: every change applied since Activate, newest first, live. Each one is
// a revision; the list of them is the appliance's activity log, and there is no other. Each but the
// newest opens its own sheet over this one, which rolls back to it.
//
// It shows what the `revisions` topic sends: the newest page of them, sent again with each new one, which
// changes which of them the router is set up as now (`same_as_now`: such a one's sheet rules out Roll back).
import { useLive } from '../api/live'
import { useOpenSheet, type SheetProps } from '../daily/sheets'
import { BottomSheet } from '../ui/BottomSheet'
import { RevisionRow } from './RevisionRow'
import { RevisionSheet } from './RevisionSheet'

export function HistorySheet({ open, onClose }: SheetProps) {
  return (
    <BottomSheet open={open} onClose={onClose} label="History">
      <div className="flex items-center gap-3">
        <span className="text-4xl" aria-hidden="true">🕘</span>
        <h2 className="text-xl font-semibold">History</h2>
      </div>
      <Revisions />
    </BottomSheet>
  )
}

/** The revisions, newest first: a new one arrives at the end of the topic's items, so they are put in order here. */
function Revisions() {
  const revisions = useLive('revisions')
  const openSheet = useOpenSheet()
  if (!revisions) return null
  const newestFirst = [...revisions].sort((a, b) => Number(b.id) - Number(a.id))
  // The newest has the longest number: every row's number column is as wide as it.
  const digits = newestFirst[0]?.id.length ?? 1
  return (
    <ol className="mt-4 divide-y divide-slate-100 rounded-2xl bg-white px-4 py-1 shadow-sm">
      {newestFirst.map((r, n) => (
        // The newest is where the appliance is now: there is nothing to roll back to.
        <RevisionRow key={r.id} revision={r} digits={digits} onOpen={n === 0 ? undefined : () => openSheet((sheet) => <RevisionSheet id={r.id} {...sheet} />)} />
      ))}
    </ol>
  )
}
