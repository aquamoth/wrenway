// One revision in the history: what changed, and under it, in its status line, when and who.
//
// Nothing can be done with a revision yet, so its row has no chevron (docs/design/interaction.md: a
// row that can be acted on opens a bottom sheet). Once a revision can be rolled back to, the row's
// content goes in a button with a chevron that opens the revision's own sheet, which holds Roll back.
import type { Revision, Schemas } from '../api/client'

/** How each kind of client is named in a status line; a new kind fails the build until it has words. */
const VIA: Record<Schemas['Via'], string> = {
  web: 'web UI',
  agent: 'AI agent',
  cli: 'command line',
}

/** When, in the browser's own language: the date and the minute. */
const WHEN = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' })

export function RevisionRow({ revision }: { revision: Revision }) {
  const { made_at, made_by, summary } = revision.status
  return (
    <li className="py-2.5">
      <span className="block font-medium break-words">{summary}</span>
      <span className="block text-xs text-slate-500">
        {WHEN.format(new Date(made_at))} · {made_by ? `${made_by.account}, ${VIA[made_by.via]}` : 'the appliance'}
      </span>
    </li>
  )
}
