// One revision in the history: its number in the first column, then what changed, and under it, in
// its status line, when and who.
//
// The number is the revision's id, the one every other place names it by: a summary such as "Rolled
// back to revision 9" or "Reverted revision 12: …", its sheet's Roll back to revision 9, the API. It
// is muted and right-aligned in a column as wide as the longest number in the list, so the numbers
// line up and every summary starts at the same place. Screen readers hear "Revision 9" first.
//
// A revision that can be rolled back to is a button with a chevron, opening its own sheet, which
// holds Roll back (docs/design/interaction.md: a row that can be acted on opens a bottom sheet). The
// newest one, which the appliance is at now, has nothing to act on, so it is a plain row.
import type { Revision, Schemas } from '../api/client'

/** How each kind of client is named in a status line; a new kind fails the build until it has words. */
const VIA: Record<Schemas['Via'], string> = {
  web: 'web UI',
  agent: 'AI agent',
  cli: 'command line',
}

/** When, in the browser's own language: the date and the minute. */
const WHEN = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' })

/** When and who, as a revision's status line says it: the appliance itself made a revert nobody confirmed. */
export function madeWhenBy(revision: Revision): string {
  const { made_at, made_by } = revision.status
  return `${WHEN.format(new Date(made_at))} · ${made_by ? `${made_by.account}, ${VIA[made_by.via]}` : 'the appliance'}`
}

/** `digits` is how many the longest number in the list has: the number column is that wide. */
export function RevisionRow({ revision, digits, onOpen }: { revision: Revision; digits: number; onOpen?: () => void }) {
  const content = (
    <span className="flex min-w-0 flex-1 items-baseline gap-3">
      <span className="shrink-0 text-right text-sm text-slate-400 tabular-nums" style={{ width: `${digits}ch` }}>
        <span className="sr-only">Revision </span>
        {revision.id}
      </span>{' '}
      <span className="min-w-0 flex-1">
        <span className="block font-medium break-words">{revision.status.summary}</span>
        <span className="block text-xs text-slate-500">{madeWhenBy(revision)}</span>
      </span>
    </span>
  )
  if (!onOpen) return <li className="flex py-2.5">{content}</li>
  return (
    <li>
      <button type="button" onClick={onOpen} className="flex w-full items-center gap-3 py-2.5 text-left active:bg-slate-50">
        {content}
        <span className="text-slate-400" aria-hidden="true">›</span>
      </button>
    </li>
  )
}
