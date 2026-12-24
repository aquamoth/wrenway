// A speed test (#417) as a section of a sheet: what it measured, or measures now, with the speed of its
// port, and Test, or Stop while it runs. On the router's sheet it is the internet's (`internet`), on a
// switch's or an access point's its own. What the model can't measure says so, and has its port's speed.
// SpeedSheet.tsx has them all.
import type { ReactNode } from 'react'
import { api } from '../api/client'
import { useLive } from '../api/live'
import { write } from '../api/write'
import { speedText } from '../infrastructure/ItemLinks'
import { cx } from '../ui/cx'
import { Section } from '../ui/Section'
import { blocked, useSend } from '../ui/send'
import { Spinner } from '../ui/Spinner'
import { speedIn, useTrafficUnit } from '../ui/trafficUnit'
import { delayText, figures, stateLine, type SpeedLine, type SpeedTest } from './line'

const WHEN = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' })
const COLOUR = { plain: 'text-slate-500', busy: 'text-slate-600', attention: 'text-orange-700' } satisfies Record<SpeedLine['tone'], string>

export function SpeedSection({ id, title = 'Speed' }: { id: string; title?: string }) {
  const test = useLive('speed_tests')?.find((t) => t.id === id)
  // One not adopted yet has its next step at the foot of its sheet.
  if (!test || test.status.cannot === 'not_adopted') return null
  return (
    <Section title={title} action={<TestButton targets={[test]} />}>
      <SpeedCard test={test} />
    </Section>
  )
}

/** Runs the tests of `targets` that can run, or stops them. Nothing where none can. */
export function TestButton({ targets }: { targets: SpeedTest[] }) {
  const tests = useLive('speed_tests') ?? []
  const { hint, pending, send } = useSend()
  const running = targets.some((t) => t.status.run)
  const able = targets.filter((t) => !t.status.cannot).map((t) => t.id)
  if (!running && !able.length) return null
  const why = hint ?? (!running && tests.some((t) => t.status.run) ? 'Another speed test is running' : undefined)
  const act = () => (running ? write(api.DELETE('/api/v1/speed-tests/run')) : write(api.POST('/api/v1/speed-tests/run', { body: { targets: able } })))
  return (
    <button
      type="button"
      {...blocked(why)}
      aria-busy={!!pending || undefined}
      onClick={(e) => {
        e.currentTarget.blur()
        if (!why) send('test', act)
      }}
      className={cx('-my-2 min-h-11 px-2 text-sm font-semibold text-blue-600', why && 'cursor-not-allowed opacity-40')}
    >
      {running ? 'Stop' : 'Test'}
      {pending && <Spinner className="ml-2" />}
    </button>
  )
}

/** What a test measured or measures: its figures, its state in one line, and its port's speed. */
export function SpeedCard({ test: { status } }: { test: SpeedTest }) {
  const unit = useTrafficUnit()
  const { down, up, delay } = figures(status)
  const line = stateLine(status, (at) => WHEN.format(new Date(at)))
  const phase = status.run?.phase
  const speed = (bps?: number) => (bps === undefined ? '—' : speedIn(bps, unit))
  return (
    <div className="rounded-2xl bg-white p-4 text-sm shadow-sm">
      {status.cannot !== 'model' && (
        <dl className="mb-3 grid auto-cols-fr grid-flow-col gap-3">
          <Figure label="Download" unit={unit} now={phase === 'download'}>{speed(down)}</Figure>
          <Figure label="Upload" unit={unit} now={phase === 'upload'}>{speed(up)}</Figure>
          {status.server && <Figure label="Delay" unit="ms" now={phase === 'delay'}>{delay === undefined ? '—' : delayText(delay).replace(' ms', '')}</Figure>}
        </dl>
      )}
      <div className="flex justify-between gap-4">
        <p role="status" className={cx('min-w-0', COLOUR[line.tone])}>
          {line.tone === 'busy' && <Spinner className="mr-2" />}
          {line.text}
        </p>
        {status.port_mbps && <p className="shrink-0 text-slate-500">Port {speedText(status.port_mbps)}</p>}
      </div>
    </div>
  )
}

function Figure({ label, unit, now, children }: { label: string; unit: string; now: boolean; children: ReactNode }) {
  return (
    <div>
      <dt className="text-slate-500">{label}</dt>
      <dd className={cx('text-2xl font-bold tabular-nums', now && 'text-blue-600')}>
        {children}
        <span className="ml-1 text-xs font-normal text-slate-500">{unit}</span>
      </dd>
    </div>
  )
}
