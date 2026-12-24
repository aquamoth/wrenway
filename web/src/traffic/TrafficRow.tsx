// A device's or an access group's Traffic row, on its sheet (#386): what it downloads and uploads now.
// It opens its traffic in a sheet over this one.
import { useOpenSheet } from '../ui/sheets'
import { useSpeedNow } from './now'
import type { UsageOf } from './sources'
import { TrafficSheet } from './TrafficSheet'

export function TrafficRow({ of }: { of: UsageOf }) {
  const openSheet = useOpenSheet()
  const now = useSpeedNow(of)
  return (
    <button type="button" onClick={() => openSheet((sheet) => <TrafficSheet of={of} {...sheet} />)} className="mt-4 flex min-h-14 w-full items-center gap-3 rounded-2xl bg-white px-4 py-2 text-left shadow-sm active:bg-slate-50">
      <span className="min-w-0 flex-1">
        <span className="block font-semibold">Traffic</span>
        <span className="block truncate text-sm text-slate-500 tabular-nums">{now ?? '\u00a0'}</span>
      </span>
      <span className="text-xl text-slate-300" aria-hidden="true">›</span>
    </button>
  )
}
