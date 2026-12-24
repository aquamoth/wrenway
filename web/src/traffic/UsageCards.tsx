// How much was used, by the day, month and year (#387): the sum, how it compares with the period
// before and the highest speed, the bars, and what a usual week is. The whole home's is by access group,
// and a group picked shows that group's alone. The appliance counts; it is read for each period,
// again about every minute while the period goes on, and the last figures stay until the new ones are here.
import { useEffect, useState, type ReactNode } from 'react'
import { onLive, useLive } from '../api/live'
import { useGroups } from '../groups/live'
import { cx } from '../ui/cx'
import { Segmented } from '../ui/Segmented'
import { useTrafficUnit } from '../ui/trafficUnit'
import { bytesText, periodName } from './format'
import { ALL, DOWNLOAD, INFRASTRUCTURE, partsOf, type Part } from './groups'
import { DELETED } from './recording'
import { HOME, readUsage, type UsageOf } from './sources'
import { Key } from './Tip'
import { barsOf, bytesOf, comparison, highest, latestDay, PERIODS, steps, weekOf, WAYS, type Asked as AskedPeriod, type PeriodName, type Usage, type Way } from './usage'
import { UsageBars } from './UsageBars'
import { UsualWeek } from './UsualWeek'

const NAMES = Object.keys(PERIODS) as PeriodName[]
/** The access group nothing leaves: it uses nothing, so it is none to pick. */
const BLACK_HOLE = 'black_hole'

/** What is asked for, and of which group alone, if one is picked. */
type Asked = AskedPeriod & { group?: string }

/** `name` and `colour`: what the figures of a device or a group are called, and drawn in. */
export function UsageCards({ of, name = 'in all', colour = DOWNLOAD }: { of: UsageOf; name?: string; colour?: string }) {
  const [asked, setAsked] = useState<Asked>({ period: 'month' })
  const [way, setWay] = useState<Way>('Total')
  const unit = useTrafficUnit()
  const groups = useGroups() ?? []
  const { got, today, failed } = useUsage(of, asked)
  const usage = got?.usage

  const all = partsOf(groups)
  const picked = all.find((p) => p.key === got?.asked.group)
  // What the figures shown are by: every group there is anything of, or the one.
  const parts: Part[] = of.kind !== 'home' ? [{ key: 'one', name, colour }] : picked ? [picked] : all
  // From what was last asked for, so quick taps each go one on, whether it is here yet or not.
  const to = today ? steps(asked, today, usage?.counted_since) : undefined
  const step = (date?: string) => (date ? () => setAsked({ ...asked, date }) : undefined)
  const bars = usage ? barsOf(usage, way, parts) : []
  // The switches and access points are one to pick where there are any the owner trusts.
  const trusted = useLive('infrastructure')?.some((i) => i.spec.trusted && i.spec.kind !== 'appliance' && i.spec.kind !== 'inferred_switch')
  const pickable = all.filter((p) => p.key !== BLACK_HOLE && p.key !== DELETED && (p.key !== INFRASTRUCTURE || trusted || asked.group === INFRASTRUCTURE))
  // The others can't be, and are named only where there is anything of them.
  const others = usage && of.kind === 'home' && !picked ? all.filter((p, n) => !pickable.includes(p) && bars.some((b) => b.parts[n] > 0)) : []
  const compared = usage && comparison(usage, way)
  const week = usage ? weekOf(usage, way) : NO_WEEK

  return (
    <>
      <div className="rounded-2xl bg-white p-4 shadow-sm">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-1">
            <Step label="Earlier" to={step(to?.earlier)}>‹</Step>
            <h3 className="min-w-[9.5rem] text-center font-semibold" aria-live="polite">{usage ? periodName(usage.period, usage.from) : '\u00a0'}</h3>
            <Step label="Later" to={step(to?.later)}>›</Step>
          </div>
          <Segmented
            small
            aria-label="Period"
            options={NAMES}
            value={NAMES.find((n) => PERIODS[n] === asked.period)!}
            onChange={(n) => setAsked({ group: asked.group, period: PERIODS[n], date: to?.now ? undefined : asked.date })}
          />
          <Segmented small aria-label="Which way" options={WAYS} value={way} onChange={setWay} />
        </div>
        {of.kind === 'home' && (
          <div role="group" aria-label="Access groups" className="mt-3 flex flex-wrap gap-1.5 text-sm">
            <Chip on={!asked.group} onPick={() => setAsked({ ...asked, group: undefined })}>All</Chip>
            {pickable.map((p) => (
              <Chip key={p.key} on={asked.group === p.key} onPick={() => setAsked({ ...asked, group: p.key })}>
                <Key colour={p.colour} />
                <span className="truncate">{p.name}</span>
              </Chip>
            ))}
            {others.map((p) => (
              <span key={p.key} className="flex min-h-7 items-center gap-1.5 px-1 text-slate-600">
                <Key colour={p.colour} />
                {p.name}
              </span>
            ))}
          </div>
        )}
        <p className="mt-3 min-h-8 text-sm text-slate-500">
          {failed ?? (usage && (
            <>
              <b className="text-2xl font-semibold text-slate-900 tabular-nums">{bytesText(bytesOf(way, usage.total))}</b>
              {usage.so_far && ' so far'}
            </>
          ))}
        </p>
        {/* A line of its own that is always there, so the bars stay where they are. */}
        <p className="min-h-5 text-sm text-slate-500 tabular-nums">{!failed && compared}</p>
        <p className="mb-2 min-h-5 text-sm text-slate-500">{usage && highest(usage, way, unit)}</p>
        <UsageBars period={usage?.period ?? asked.period} bars={bars} parts={parts} label={usage ? `Usage in ${periodName(usage.period, usage.from)}` : 'Usage'} onOpen={(date) => setAsked({ ...asked, period: usage?.period === 'year' ? 'month' : 'day', date })} />
      </div>
      <div className="mt-3 rounded-2xl bg-white p-4 shadow-sm">
        <h3 className="mb-2 font-semibold">{week.title}</h3>
        <UsualWeek week={week} colour={parts.length === 1 ? parts[0].colour : ALL} name={parts.length === 1 ? parts[0].name : 'in all'} />
      </div>
    </>
  )
}

const NO_WEEK = { title: 'A usual week', hours: Array(7).fill(Array(24).fill(null)), byHour: Array(24).fill(null), byDay: Array(7).fill(null) }

/** A period that goes on is read again with a live reading, this long after the last time, in milliseconds: sooner while there is nothing to show. */
const [READ_AGAIN, SOONER] = [60_000, 5_000]

/** `today`: the latest day known to have begun, by the appliance's clock. */
type Answered = { got?: { asked: Asked; usage: Usage }; today?: string; failed?: string }

/** The usage as asked for: the last there is until the new is here; and why the new can't be read. */
function useUsage(of: UsageOf, asked: Asked): Answered {
  const [state, setState] = useState<Answered>({})
  const { kind } = of
  const id = of.kind === 'home' ? undefined : of.id
  useEffect(() => {
    let still = true
    let reading = false
    let next = 0
    const what: UsageOf = kind !== 'home' ? { kind, id: id! } : asked.group ? { kind: 'group', id: asked.group } : HOME
    const read = async () => {
      reading = true
      const answer = await readUsage(what, asked.period, asked.date)
      reading = false
      if (!still) return
      if ('usage' in answer) {
        const { so_far, total } = answer.usage
        next = so_far ? performance.now() + (total.received_bytes + total.sent_bytes ? READ_AGAIN : SOONER) : Infinity
        const begun = latestDay(answer.usage)
        setState(({ today = '' }) => ({ got: { asked, usage: answer.usage }, today: begun > today ? begun : today }))
      } else {
        next = performance.now() + SOONER
        setState((was) => ({ ...was, failed: answer.failed }))
      }
    }
    void read()
    const stop = onLive('traffic', () => {
      if (!reading && performance.now() >= next) void read()
    })
    return () => {
      still = false
      stop()
    }
  }, [kind, id, asked])
  return state
}

/** To the period before or after, or grey where there is none. */
function Step({ label, to, children }: { label: string; to?: () => void; children: string }) {
  return (
    <button type="button" aria-label={label} disabled={!to} onClick={to} className="flex size-10 items-center justify-center rounded-lg text-2xl text-slate-600 active:bg-slate-100 disabled:text-slate-300">
      {children}
    </button>
  )
}

function Chip({ on, onPick, children }: { on: boolean; onPick: () => void; children: ReactNode }) {
  return (
    <button type="button" aria-pressed={on} onClick={onPick} className={cx('flex min-h-9 max-w-full items-center gap-1.5 rounded-full border px-3', on ? 'border-slate-300 bg-slate-200 font-semibold' : 'border-slate-200 text-slate-600')}>
      {children}
    </button>
  )
}
