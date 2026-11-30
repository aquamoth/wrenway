// One revision in the history: what changed, and under it, in its status line, when and who.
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

export function RevisionRow({ revision, onOpen }: { revision: Revision; onOpen?: () => void }) {
  const content = (
    <span className="min-w-0 flex-1">
      <span className="block font-medium break-words">{revision.status.summary}</span>
      <span className="block text-xs text-slate-500">{madeWhenBy(revision)}</span>
    </span>
  )
  if (!onOpen) return <li className="py-2.5">{content}</li>
  return (
    <li>
      <button type="button" onClick={onOpen} className="flex w-full items-center gap-3 py-2.5 text-left active:bg-slate-50">
        {content}
        <span className="text-slate-400" aria-hidden="true">›</span>
      </button>
    </li>
  )
}
