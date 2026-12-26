// Which sites an access group's devices or a device used, and for how long, in a bottom sheet (#390): by
// the day, week and month, the longest used first, each with its traffic and its part of a bar. A tap opens
// its domains, and in a group's its devices. All the rest is one line, Other. A group's has the switch
// that counts them, off at first. Erase, in the action bar, asks first.
import { useId, useState } from 'react'
import { api, type Device, type Group } from '../api/client'
import { useLive } from '../api/live'
import { write } from '../api/write'
import { useGroups } from '../groups/live'
import { bytesText, periodName } from '../traffic/format'
import { PeriodSteps } from '../traffic/PeriodSteps'
import { steps } from '../traffic/usage'
import { BottomSheet } from '../ui/BottomSheet'
import { ConfirmDialog } from '../ui/ConfirmDialog'
import { cx } from '../ui/cx'
import { usePending } from '../ui/pending'
import { Segmented } from '../ui/Segmented'
import { useSend } from '../ui/send'
import type { SheetProps } from '../ui/sheets'
import { Switch } from '../ui/Switch'
import { AT_FIRST, bytesOf, eraseSites, PERIODS, timeText, type PeriodName, type SitesOf, type SiteUsed, type SitesUsed } from './sites'
import { readAgain, useSites, type Asked } from './useSites'

const NAMES = Object.keys(PERIODS) as PeriodName[]

export function SitesSheet({ of, open, onClose }: SheetProps & { of: SitesOf }) {
  const devices = useLive('devices')
  const groups = useGroups()
  const [asked, setAsked] = useState<Asked>({ period: 'week' })
  const [erasing, setErasing] = useState(false)
  const { used, failed } = useSites(of, asked)
  const group = of.kind === 'group' ? groups?.find((g) => g.id === of.id) : undefined
  const name = (group ?? devices?.find((d) => of.kind === 'device' && d.id === of.id))?.spec.name
  // Gone meanwhile, as a device forgotten elsewhere.
  if (name === undefined) return null
  const to = used && steps(asked, used.today, used.kept_since)
  const step = (date?: string) => (date ? () => setAsked({ ...asked, date }) : undefined)
  const kept = !!used?.kept_since
  const erase = async () => {
    setErasing(false)
    await write(eraseSites(of))
    // Back to today: there is nothing earlier to step through now.
    setAsked({ period: asked.period })
    readAgain()
  }
  return (
    <BottomSheet open={open} onClose={onClose} label={`${name}’s sites`} actions={kept ? [{ label: 'Erase', local: true, onClick: () => setErasing(true) }] : undefined}>
      <h2 className="truncate px-1 text-xl font-semibold">{name}</h2>
      <p className="px-1 text-sm text-slate-500">Sites</p>
      {group && <CountSwitch group={group} />}
      {(kept || !group || group.spec.count_sites) && (
        <div className="mt-3 rounded-2xl bg-white p-4 shadow-sm">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <PeriodSteps name={used && periodName(used.period, used.from)} earlier={step(to?.earlier)} later={step(to?.later)} />
            <Segmented
              small
              aria-label="Period"
              options={NAMES}
              value={NAMES.find((n) => PERIODS[n] === asked.period)!}
              onChange={(n) => setAsked({ period: PERIODS[n], date: to?.now ? undefined : asked.date })}
            />
          </div>
          {failed ? <p className="mt-4 text-sm text-slate-500">{failed}</p> : used && <SiteList key={`${used.period} ${used.from}`} used={used} devices={devices ?? []} />}
        </div>
      )}
      <ConfirmDialog open={open && erasing} title={`Erase ${name}’s sites?`} action="Erase" onConfirm={erase} onCancel={() => setErasing(false)}>
        <p>Every day so far goes, for good.</p>
      </ConfirmDialog>
    </BottomSheet>
  )
}

const LABEL = 'Track time per site'

function CountSwitch({ group: { id, spec } }: { group: Group }) {
  const { hint } = useSend()
  const save = async (count_sites: boolean) => !(await write(api.PATCH('/api/v1/groups/{id}', { params: { path: { id } }, body: { spec: { count_sites } } }))).refusal
  const [on, change] = usePending(spec.count_sites, save)
  return (
    <div className="mt-4 flex min-h-14 items-center gap-3 rounded-2xl bg-white px-4 shadow-sm">
      <span className="min-w-0 flex-1 font-medium">{LABEL}</span>
      <Switch label={LABEL} on={on} has={spec.count_sites} hint={hint} onChange={(on) => change(() => on)} />
    </div>
  )
}

function SiteList({ used: { sites, other }, devices }: { used: SitesUsed; devices: Device[] }) {
  const [all, setAll] = useState(false)
  const rest = bytesOf(other)
  if (!sites.length && !rest) return <p className="mt-4 text-sm text-slate-500">Nothing used.</p>
  const shown = all ? sites : sites.slice(0, AT_FIRST)
  return (
    <>
      <ul className="mt-3 divide-y divide-slate-100">
        {shown.map((site) => <Site key={site.site} site={site} most={sites[0].minutes} devices={devices} />)}
        {shown.length === sites.length && rest > 0 && (
          <li className="flex min-h-12 items-center justify-between gap-3 text-slate-500">
            <span>Other</span>
            <span className="text-sm tabular-nums">{bytesText(rest)}</span>
          </li>
        )}
      </ul>
      {shown.length < sites.length && (
        <button type="button" onClick={() => setAll(true)} className="min-h-11 w-full rounded-xl font-semibold text-blue-600 active:bg-blue-50">
          Show all {sites.length}
        </button>
      )}
    </>
  )
}

/** One site: its name, how long, and a bar as long as its part of the longest. It opens where there is more to tell of it. */
function Site({ site, most, devices }: { site: SiteUsed; most: number; devices: Device[] }) {
  const [open, setOpen] = useState(false)
  const id = useId()
  const names = site.devices.map((used) => ({ ...used, name: devices.find((d) => d.id === used.device)?.spec.name })).filter((used) => used.name !== undefined)
  const more = site.domains.length > 0 || names.length > 0
  const row = (
    <>
      <span className="flex items-baseline gap-2">
        <span className="min-w-0 flex-1 truncate font-medium">{site.name}</span>
        <span className="text-sm font-semibold tabular-nums">{timeText(site.minutes)}</span>
        {more && <span aria-hidden="true" className={cx('w-3 text-center text-xl leading-none text-slate-300 transition-transform motion-reduce:transition-none', open && 'rotate-90')}>›</span>}
      </span>
      <span className={cx('mt-0.5 flex items-center gap-3', more && 'mr-5')}>
        <span aria-hidden="true" className="h-1.5 flex-1 rounded-full bg-slate-100">
          <span className="block h-full min-w-1.5 rounded-full bg-indigo-500" style={{ width: `${(100 * site.minutes) / most}%` }} />
        </span>
        <span className="w-16 text-right text-xs text-slate-500 tabular-nums">{bytesText(bytesOf(site))}</span>
      </span>
    </>
  )
  if (!more) return <li className="py-3">{row}</li>
  return (
    <li>
      <button type="button" aria-expanded={open} aria-controls={id} onClick={() => setOpen(!open)} className="block w-full py-3 text-left">
        {row}
      </button>
      {open && (
        <div id={id} className="mr-5 mb-3 rounded-xl bg-slate-50 px-3 py-1 text-sm">
          {names.map((used) => <Line key={used.device} name={used.name!} value={timeText(used.minutes)} />)}
          {names.length > 0 && site.domains.length > 0 && <hr className="my-1 border-slate-200" />}
          {site.domains.map((used) => <Line key={used.domain} name={used.domain} value={bytesText(bytesOf(used))} faint />)}
        </div>
      )}
    </li>
  )
}

function Line({ name, value, faint = false }: { name: string; value: string; faint?: boolean }) {
  return (
    <div className={cx('flex min-h-8 items-center justify-between gap-3', faint && 'text-slate-500')}>
      <span className="truncate">{name}</span>
      <span className="shrink-0 tabular-nums">{value}</span>
    </div>
  )
}
