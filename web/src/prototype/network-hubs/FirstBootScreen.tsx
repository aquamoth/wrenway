// PROTOTYPE (#161, #168), throwaway: first boot's view of the network, on the same map as the Network
// tab. There is no scan: switches and access points appear by themselves as the router hears them,
// here an access point, then an extender on its Wi-Fi, then another switch. An item not trusted yet
// is greyed, Untrusted under its name: the router lets nothing through it. Trust goes outward from the
// router one hop at a time: an item behind a switch that isn't trusted yet is greyed too, with what
// it waits for under its name, and its Trust says the same. A tap on an item opens its sheet: Trust
// first (this is mine, so the router may read it), then the hand-setup steps, then Check its settings,
// which confirms them. Both buttons keep their places at the foot of the sheet, and show what has
// happened in themselves.
import { useEffect, useMemo, useState } from 'react'
import { ActionBar, type Action } from '../../ui/ActionBar'
import { BottomSheet } from '../../ui/BottomSheet'
import { InlineField } from '../../ui/InlineField'
import { Spinner } from '../../ui/Spinner'
import { cx } from '../../ui/cx'
import { FIRST_BOOT, HEARD_AFTER, heardSoFar, index, portSteps, type Attach, type Item } from './data'
import { HubIcon } from './art'
import { StarMap, type Mark } from './StarMap'

type Setup = { address: 'dhcp' | 'fixed'; fixed: string; checking: boolean; checked: boolean; trusted: boolean }

const FIXED: Record<string, string> = { office: '192.168.1.2', ap1: '192.168.1.3', hall: '192.168.1.4', ext: '192.168.1.5' }
const SECRET = 'k7Qm-2xPa-9vRt-4hLw'

function renamed(item: Item, names: Record<string, string>): Item {
  return { ...item, name: names[item.id] ?? item.name, children: item.children.map((a) => ({ ...a, item: renamed(a.item, names) })) }
}

const EVERYTHING = [...index(FIRST_BOOT).all.keys()]

export function FirstBootScreen() {
  const [names, setNames] = useState<Record<string, string>>({})
  const [setups, setSetups] = useState<Record<string, Setup>>({})
  const [sheet, setSheet] = useState<string | null>(null)
  const [open, setOpen] = useState(false)
  // What the router has heard so far: the rest arrives by itself.
  const [heard, setHeard] = useState<ReadonlySet<string>>(() => new Set(EVERYTHING.filter((id) => !(id in HEARD_AFTER))))
  useEffect(() => {
    const timers = Object.entries(HEARD_AFTER).map(([id, ms]) => setTimeout(() => setHeard((h) => new Set([...h, id])), ms))
    return () => timers.forEach(clearTimeout)
  }, [])
  const root = useMemo(() => renamed(heardSoFar(FIRST_BOOT, heard), names), [heard, names])
  const { parent, all } = useMemo(() => index(root), [root])

  const setupOf = (id: string): Setup => setups[id] ?? { address: 'dhcp', fixed: FIXED[id] ?? '', checking: false, checked: false, trusted: false }
  const change = (id: string, patch: Partial<Setup>) => setSetups((s) => ({ ...s, [id]: { ...(s[id] ?? setupOf(id)), ...patch } }))
  const trusted = (id: string) => id === root.id || setupOf(id).trusted
  /** The hub nearest the router that isn't trusted yet, on the way to this one. */
  const waitsFor = (id: string): Item | undefined => {
    let blocker: Item | undefined
    for (let p = parent.get(id); p; p = parent.get(p.item.id)) if (!trusted(p.item.id)) blocker = p.item
    return blocker
  }
  const mark = (item: Item): Mark | undefined => {
    if (item.id === root.id || item.kind === 'internet') return undefined
    const blocker = waitsFor(item.id)
    if (blocker) return { dim: true, caption: `Trust ${blocker.name} first` }
    // Not trusted yet: greyed like what waits behind it, since the router lets nothing through it yet.
    return trusted(item.id) ? { trusted: true } : { dim: true, untrusted: true }
  }

  const actions: Action[] = [{ label: 'Next', primary: true, leaves: true, local: true }]

  const item = sheet ? all.get(sheet) : undefined
  const link = sheet ? parent.get(sheet) : undefined

  return (
    <div className="flex h-dvh flex-col bg-slate-100 text-slate-900">
      <div className="mx-auto w-full max-w-md shrink-0 px-5 pt-4">
        <div className="flex h-9 items-center">
          <div className="w-24 text-sm font-semibold text-blue-600">‹ Back</div>
          <div className="flex flex-1 justify-center gap-1.5" aria-hidden="true">
            {Array.from({ length: 7 }, (_, i) => (
              <span key={i} className={cx('h-1.5 w-6 rounded-full', i <= 3 ? 'bg-blue-600' : 'bg-slate-200')} />
            ))}
          </div>
          <div className="w-24" />
        </div>
        <h1 className="mt-4 text-center text-3xl font-bold">Your network</h1>
      </div>
      <div className="min-h-0 flex-1">
        <StarMap
          root={root}
          onOpen={(i) => {
            if (i.id === root.id) return
            setSheet(i.id)
            setOpen(true)
          }}
          mark={mark}
          tapOpens
          initial="office"
        />
      </div>
      <div className="pb-safe mx-auto w-full max-w-md shrink-0 px-5 pt-3 pb-5">
        <ActionBar actions={actions} />
      </div>
      {item && link && (
        <BottomSheet open={open} onClose={() => setOpen(false)} label={item.name}>
          <FoundSheet item={item} attach={link.attach} setup={setupOf(item.id)} change={(p) => change(item.id, p)} rename={(name) => setNames((n) => ({ ...n, [item.id]: name }))} />
          <TrustBar setup={setupOf(item.id)} blocker={waitsFor(item.id)} change={(p) => change(item.id, p)} />
        </BottomSheet>
      )}
    </div>
  )
}

/**
 * Trust, then Check its settings, side by side at the foot of the sheet, each always in its own place:
 * what has happened shows in the button itself. Trust turns into Trusted ✓, grey; Check, which needs
 * the trust to read the switch, turns from grey to blue once trusted, spins while it checks, and then
 * says what it found, and checks again on a tap.
 */
function TrustBar({ setup, blocker, change }: { setup: Setup; blocker: Item | undefined; change: (p: Partial<Setup>) => void }) {
  const canTrust = !setup.trusted && !blocker
  const canCheck = setup.trusted && !setup.checking
  const check = () => {
    change({ checking: true })
    setTimeout(() => change({ checking: false, checked: true }), 1400)
  }
  const button = 'min-h-14 rounded-2xl px-2 font-bold leading-tight'
  return (
    <div className="sticky -bottom-8 -mx-5 -mb-8 mt-4 grid grid-cols-2 gap-3 bg-slate-50 px-5 pt-3 pb-9">
      <button type="button" disabled={!canTrust} onClick={() => change({ trusted: true })} className={cx(button, canTrust ? 'bg-blue-600 text-lg text-white active:bg-blue-700' : 'bg-slate-200 text-slate-500', blocker && 'text-sm')}>
        {setup.trusted ? 'Trusted ✓' : blocker ? `Trust ${blocker.name} first` : 'Trust'}
      </button>
      <button
        type="button"
        disabled={!canCheck}
        aria-busy={setup.checking || undefined}
        onClick={check}
        className={cx(button, !setup.trusted ? 'bg-slate-200 text-slate-400' : setup.checked && !setup.checking ? 'bg-white text-emerald-700 ring-2 ring-emerald-500 ring-inset' : 'bg-blue-600 text-white active:bg-blue-700')}
      >
        {setup.checking ? (
          <>
            Checking
            <Spinner className="ml-2" />
          </>
        ) : setup.checked ? (
          'Settings OK ✓'
        ) : (
          'Check settings'
        )}
      </button>
    </div>
  )
}

function FoundSheet({ item, attach, setup, change, rename }: { item: Item; attach: Attach; setup: Setup; change: (p: Partial<Setup>) => void; rename: (name: string) => void }) {
  const steps = portSteps(item, attach)
  return (
    <>
      <div className="flex items-center gap-3">
        <HubIcon item={item} />
        <InlineField label="Name" value={item.name} save={async (name) => (rename(name), true)} maxLength={40} className="min-w-0 flex-1" />
      </div>
      <p className="mt-4 text-slate-600">{item.modelName}, {attach.port !== undefined ? `on port ${attach.port}` : 'over Wi-Fi'}. Set it up by hand from its own settings page:</p>
      <ol className="mt-3 list-decimal space-y-3 rounded-2xl bg-white py-4 pr-4 pl-9 shadow-sm marker:text-slate-400">
        <li>
          Its address:
          <div className="mt-2 flex flex-col gap-2">
            <label className="flex items-center gap-2">
              <input type="radio" name="address" checked={setup.address === 'dhcp'} onChange={() => change({ address: 'dhcp' })} className="size-4 accent-blue-600" />
              Leave it on DHCP (recommended)
            </label>
            <label className="flex items-center gap-2">
              <input type="radio" name="address" checked={setup.address === 'fixed'} onChange={() => change({ address: 'fixed' })} className="size-4 accent-blue-600" />
              <span className="shrink-0">A fixed address</span>
              {setup.address === 'fixed' && (
                <input aria-label="Fixed address" value={setup.fixed} onChange={(e) => change({ fixed: e.target.value })} inputMode="decimal" className="min-w-0 flex-1 rounded-lg bg-slate-100 px-2 py-1 font-mono text-sm outline-none focus:ring-2 focus:ring-blue-500" />
              )}
            </label>
          </div>
        </li>
        <li>
          SNMP v2c on, read-only, with the community <code className="font-mono">public</code>.
        </li>
        {steps.map((s) => (
          <li key={s}>{s}</li>
        ))}
        <li>
          RADIUS server: 192.168.1.1, port 1812, with this secret:
          <span className="mt-1 flex items-center justify-between gap-3">
            <code className="font-mono break-all select-all">{SECRET}</code>
            <button type="button" onClick={() => void navigator.clipboard?.writeText(SECRET)} className="min-h-10 shrink-0 rounded-lg px-2 text-sm font-semibold text-blue-600 active:bg-blue-50">
              Copy
            </button>
          </span>
        </li>
        <li>RADIUS Disconnect (dynamic authorization) on, from the router, port 3799.</li>
      </ol>
    </>
  )
}
