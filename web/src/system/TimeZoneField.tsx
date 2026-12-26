// The router's time zone, in a picker of every one it knows, by the part of the world it is in
// (system/timeZone.ts): a row of the Settings tab, and of setup's last step while the router knows none.
// It is saved as it is chosen. While none is known it says "Choose a time zone".
import { cx } from '../ui/cx'
import { usePending } from '../ui/pending'
import { blocked, useSend } from '../ui/send'
import { byRegion, type TimeZone } from './timeZone'

export function TimeZoneField({ timeZone, save }: { timeZone: TimeZone; save: (name: string) => Promise<boolean> }) {
  const { hint } = useSend()
  const [chosen, step] = usePending(timeZone.spec.name ?? '', save)
  const zones = timeZone.status.zones
  return (
    <label className="flex min-w-0 flex-1 items-center gap-3">
      <span className="flex-1 font-medium whitespace-nowrap">Time zone</span>
      <select
        value={chosen}
        disabled={!!hint}
        {...blocked(hint)}
        onChange={(e) => {
          const next = e.target.value
          step(() => next)
        }}
        // The clear border keeps the browser's own arrow off the edge, as on a plugin's settings.
        className={cx('min-h-11 max-w-56 min-w-0 rounded-xl border-r-12 border-transparent bg-white pl-2 text-base shadow-sm outline-none focus:ring-2 focus:ring-blue-500', hint ? 'cursor-not-allowed text-slate-400' : 'text-slate-900')}
      >
        {chosen === '' && <option value="" disabled>Choose a time zone</option>}
        {/* One saved that isn't of a place, such as Etc/GMT-1. */}
        {chosen !== '' && !zones.includes(chosen) && <option value={chosen}>{chosen}</option>}
        {byRegion(zones).map(({ region, zones }) => {
          const options = zones.map((z) => <option key={z.name} value={z.name}>{z.place}</option>)
          return region ? <optgroup key={region} label={region}>{options}</optgroup> : options
        })}
      </select>
    </label>
  )
}
