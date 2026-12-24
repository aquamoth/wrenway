// Every speed test in a bottom sheet the Home tab's card opens (#417): the internet, with the server it is
// measured against, then each switch and access point, so that the slow one stands out. A node's row
// opens its own sheet.
import { useLive } from '../api/live'
import { InfrastructureSheet } from '../infrastructure/InfrastructureSheet'
import { speedText } from '../infrastructure/ItemLinks'
import { BottomSheet } from '../ui/BottomSheet'
import { cx } from '../ui/cx'
import { Section } from '../ui/Section'
import { useOpenSheet, type SheetProps } from '../ui/sheets'
import { useTrafficUnit } from '../ui/trafficUnit'
import { INTERNET, shortLine, type SpeedTest } from './line'
import { SpeedCard, TestButton } from './Speed'

export const SPEED_ICON = '⏱️'

export function SpeedSheet({ open, onClose }: SheetProps) {
  const tests = useLive('speed_tests') ?? []
  const internet = tests.find((t) => t.id === INTERNET)
  const nodes = tests.filter((t) => t.id !== INTERNET)
  return (
    <BottomSheet open={open} onClose={onClose} label="Speed">
      <div className="flex items-center gap-3">
        <span className="text-4xl" aria-hidden="true">{SPEED_ICON}</span>
        <h2 className="text-xl font-semibold">Speed</h2>
      </div>
      {internet && (
        <Section title="Internet" action={<TestButton targets={[internet]} />}>
          <SpeedCard test={internet} />
          <p className="mt-2 px-1 text-xs text-slate-500">{internet.status.server} sees your public address.</p>
        </Section>
      )}
      {nodes.length > 0 && (
        <Section title="At home" action={<TestButton targets={nodes} />}>
          <ul className="divide-y divide-slate-100 rounded-2xl bg-white px-4 py-1 shadow-sm">
            {nodes.map((t) => <NodeRow key={t.id} test={t} />)}
          </ul>
        </Section>
      )}
    </BottomSheet>
  )
}

function NodeRow({ test: { id, status } }: { test: SpeedTest }) {
  const name = useLive('infrastructure')?.find((i) => i.id === id)?.spec.name ?? id
  const openSheet = useOpenSheet()
  const { tone, text } = shortLine(status, useTrafficUnit())
  return (
    <li>
      <button
        type="button"
        onClick={(e) => {
          e.currentTarget.blur()
          openSheet((sheet) => <InfrastructureSheet id={id} {...sheet} />)
        }}
        className="flex min-h-14 w-full items-center gap-3 py-2 text-left active:bg-slate-50"
      >
        <span className="min-w-0 flex-1">
          <span className="block truncate font-medium">{name}</span>
          <span className={cx('block truncate text-sm tabular-nums', tone === 'attention' ? 'text-orange-700' : 'text-slate-500')}>{text}</span>
        </span>
        {status.port_mbps && <span className="shrink-0 text-sm text-slate-500">Port {speedText(status.port_mbps)}</span>}
        <span className="text-xl text-slate-300" aria-hidden="true">›</span>
      </button>
    </li>
  )
}
