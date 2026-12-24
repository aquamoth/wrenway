// A line of ./stage.ts in words and colour: green is fine, orange the owner's to look at, red doesn't
// work, and a spinner says the router is at it.
import { cx } from '../ui/cx'
import { Spinner } from '../ui/Spinner'
import type { Line, Tone } from './stage'

export const COLOUR: Record<Tone, string> = { plain: '', good: 'text-emerald-700', busy: 'text-slate-600', attention: 'text-orange-700', bad: 'text-red-700' }

export function StatusText({ line }: { line: Line }) {
  return (
    <span role="status" className={COLOUR[line.tone]}>
      {line.tone === 'busy' && <Spinner className="mr-2" />}
      {line.text}
    </span>
  )
}
