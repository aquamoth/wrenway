// How much a configuration file holds, or how much of it is restored (#400): **Everything**, or the
// **Settings** alone. Everything adds the traffic history, the floor plans and what the plugins keep,
// so a router restored from it signs in to their services as the one that was saved: the line under the
// choice says so wherever a file is made.
import { Segmented } from '../ui/Segmented'

const CHOICES = ['Everything', 'Settings'] as const

export function HowMuch({ label, everything, onChange, says }: {
  label: string
  everything: boolean
  onChange: (everything: boolean) => void
  /** The line under the choice. */
  says: string
}) {
  return (
    <div className="flex flex-col gap-2 px-1">
      <Segmented aria-label={label} options={CHOICES} value={everything ? 'Everything' : 'Settings'} onChange={(choice) => onChange(choice === 'Everything')} />
      <p className="text-sm text-slate-600">{says}</p>
    </div>
  )
}
