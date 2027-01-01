// The Network tab: the network map (#169), a star of hubs with a fisheye focus, live, filling the
// screen under the heading, from edge to edge of the window. The household's Wi-Fi is on the Home tab
// (WifiTile). There is no scan (#168): a switch or an access point plugged in shows up by itself once
// the router hears it.
//
// A sheet opened from the map can follow to another item (infrastructure/follow.ts): a Wi-Fi client
// in its access point's list, the item at the other end of its cable (a hub's port panel, a
// "Connected to" row). The map's focus moves there and the sheet switches to that item's, a hub's
// opening on the port the cable arrives on (#172).
//
// The map (NetworkMap.tsx) is drawn from the tree of what hangs off what (tree.ts). The funnel right
// of the heading opens the filters (Filters.tsx), which pick which known devices it draws, online ones
// only at first; what the web UI hides (devices/shown.ts) it never draws. Where the network doesn't
// carry out the router's plan, an anomaly the owner hasn't accepted draws what it is on orange: a
// hub's outline, an interface, the line leaving it. A device on its way to its group's subnet (#197)
// says so after its group in its mark: "moving, by 12:02", or "not moved" once it is past then
// (devices/moving.ts); one still on an old IP (#321) says that, orange (mark.ts). First boot's
// Your network step draws the same map (setup/scan/ScanStep.tsx).
//
// A tap on the Internet opens its sheet, and one on a phone on the router's USB that phone's (#507,
// ../../wan/). While the internet port has no internet, the Internet's line is red; a phone's that
// doesn't share its internet is orange while the home has none.
//
// Arrange, beside the funnel, lets the owner put the home's floor plans behind the map and drag items to
// where they are (#419, ArrangeMap.tsx). Meanwhile Done and Cancel stand in its place: Done saves it all
// at once, Cancel drops it. Where an access point that was measured is placed elsewhere, Done first asks whether
// it moved in the house: what was measured of it goes then (#421). The filters pick what is drawn there too; what they leave out stays placed.
//
// The grid beside the funnel turns the fisheye on or off, for a flat map (#477, fisheye.ts): off to begin with
// over floor plans, and on without them. The map is flat while arranging, whichever it is.
//
// Plans on several levels of the home (#519) are looked at one level at a time: the steps in the map's corner
// (LevelPicker.tsx) go from one that has a plan to the next, and while arranging to every level.
//
// With floor plans there, Wi-Fi coverage at the foot of the map shows the heatmaps of the access points
// instead (#421, Coverage.tsx), without the devices. Measure and Done stand beside the heading then: Done
// ends the measuring first, and then the coverage.
//
// The Internet, the router and each switch and access point have a dot before their names that says
// whether they are reachable, live (the Internet by its own cable, or its phone where there is no cable, the router while
// this page reaches it, the rest while the appliance sees them). While this page can't reach the
// appliance nothing else can be known, so the other dots turn grey.
import { useMemo, useState, type ReactNode } from 'react'
import { api, type Wan } from '../../api/client'
import { useLive, useReachable } from '../../api/live'
import { write } from '../../api/write'
import type { TabProps } from '../../daily/tab'
import { useOpenTarget } from '../../infrastructure/openTarget'
import { ConfirmDialog } from '../../ui/ConfirmDialog'
import { cx } from '../../ui/cx'
import { blocked, useSend } from '../../ui/send'
import { useOpenSheet } from '../../ui/sheets'
import { Spinner } from '../../ui/Spinner'
import { reached as internetThere } from '../../wan/internet'
import { InternetSheet } from '../../wan/InternetSheet'
import { PhoneSheet } from '../../wan/PhoneSheet'
import { ArrangeMap } from './ArrangeMap'
import { arrange, useDraft } from './arranging'
import type { Reach } from './art'
import { setFisheye, useFisheye } from './fisheye'
import { useFilter } from './filter'
import { Coverage } from './Coverage'
import { Funnel } from './Filters'
import { setLevel, useLevel } from './level'
import { LevelPicker } from './LevelPicker'
import { useMark } from './mark'
import { NetworkMap } from './NetworkMap'
import { levelsOf, movedOnPlans, nearestLevel, type FloorPlans } from './plans'
import { keyOf, ROUTER, tree, type Node } from './tree'

export function NetworkTab({ go }: TabProps) {
  const wan = useLive('wans')?.[0]
  const infrastructure = useLive('infrastructure')
  const links = useLive('links')
  const anomalies = useLive('anomalies')
  const devices = useLive('devices')
  const floorPlans = useLive('floor_plans')?.[0]
  const draft = useDraft()
  const mark = useMark()
  const reached = useReachable()
  const openSheet = useOpenSheet()
  const filter = useFilter()
  const fisheye = useFisheye(floorPlans)
  const [focus, setFocus] = useState<{ key: string }>()
  const [coverage, setCoverage] = useState<'shown' | 'measuring'>()

  const levels = useMemo(() => (floorPlans ? levelsOf(floorPlans) : []), [floorPlans])
  const wanted = useLevel()
  const level = draft && !coverage ? wanted : nearestLevel(levels, wanted)

  const root = useMemo(() => infrastructure && links && devices && tree(infrastructure, links, coverage ? [] : devices, filter, anomalies, coverage || draft ? undefined : wan), [infrastructure, links, devices, filter, anomalies, coverage, draft, wan])

  const known = (reach: Reach): Reach => (reached ? reach : 'unknown')
  const reach = (node: Node): Reach => (node.id === ROUTER ? state(reached) : known(state(node.online)))
  const openTarget = useOpenTarget(go, (to) => setFocus({ key: keyOf(to.kind, to.id) }))
  const onOpen = (node: Node) => {
    if (node.kind === 'internet') openSheet((sheet) => <InternetSheet daily {...sheet} />)
    else if (node.kind === 'phone') openSheet((sheet) => <PhoneSheet daily id={node.id} {...sheet} />)
    else openTarget({ kind: node.kind === 'device' ? 'device' : 'item', id: node.id })
  }

  const drawMap = (root: Node, floorPlans: FloorPlans, wan: Wan) => {
    const all = { root, reach, internet: known(internet(wan)), mark }
    if (coverage) return <Coverage {...all} floorPlans={floorPlans} level={level} measuring={coverage === 'measuring'} />
    if (draft) return <ArrangeMap {...all} draft={draft} level={level} />
    return <NetworkMap {...all} onOpen={onOpen} focus={focus} floorPlans={floorPlans} level={level} flat={!fisheye} />
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="mt-6 mb-3 flex items-center justify-between gap-2">
        <h1 className="flex-1 text-2xl font-bold">{coverage ? 'Coverage' : 'Network'}</h1>
        {coverage && (
          <>
            {coverage === 'shown' && <HeadButton onClick={() => setCoverage('measuring')}>Measure</HeadButton>}
            <HeadButton primary onClick={() => setCoverage(coverage === 'measuring' ? 'shown' : undefined)}>
              Done
            </HeadButton>
          </>
        )}
        {coverage ? null : draft && floorPlans ? <Finish draft={draft} saved={floorPlans} /> : floorPlans && <HeadButton onClick={() => arrange(() => floorPlans)}>Arrange</HeadButton>}
        {!coverage && !draft && floorPlans && <FisheyeToggle on={fisheye} onChange={(on) => setFisheye(on, floorPlans)} />}
        {!coverage && <Funnel />}
      </div>
      {/* From edge to edge of the window, whatever the column's width. */}
      <div className="relative min-h-64 flex-1" style={{ marginInline: 'calc(50% - 50vw)' }}>
        {/* Nothing until the appliance has said. */}
        {wan && root && floorPlans && drawMap(root, floorPlans, wan)}
        {root && floorPlans && (draft && !coverage ? <LevelPicker level={level} onChange={setLevel} /> : levels.length > 1 && <LevelPicker level={level} levels={levels} onChange={setLevel} />)}
        {!coverage && !draft && !!floorPlans?.spec.plans.length && (
          <div className="pointer-events-none absolute inset-x-0 bottom-3 flex justify-center">
            <div className="pointer-events-auto">
              <HeadButton onClick={() => setCoverage('shown')}>Wi-Fi coverage</HeadButton>
            </div>
          </div>
        )}
      </div>
    </div>
  )
}

/** What ends the arranging: Done saves it, Cancel drops it. */
function Finish({ draft, saved }: { draft: FloorPlans; saved: FloorPlans }) {
  const { hint, pending, send } = useSend()
  const infrastructure = useLive('infrastructure')
  /** Those there is still to ask about, and those that moved. */
  const [asking, setAsking] = useState<{ left: string[]; moved: string[] }>()
  const save = async (moved: string[]) => {
    const { data } = await write(api.PATCH('/api/v1/floor-plans', { body: { spec: draft.spec, moved } }))
    setAsking(undefined)
    if (data) arrange(() => undefined)
  }
  const done = () => {
    const left = movedOnPlans(saved, draft).filter((id) => saved.status.measurements.some((m) => m.signals.some((s) => s.access_point === id)))
    if (left.length) setAsking({ left, moved: [] })
    else send('done', () => save([]))
  }
  const answer = (hasMoved: boolean) => {
    const [id, ...left] = asking!.left
    const moved = hasMoved ? [...asking!.moved, id] : asking!.moved
    return left.length ? setAsking({ left, moved }) : save(moved)
  }
  return (
    <>
      <HeadButton onClick={() => arrange(() => undefined)}>Cancel</HeadButton>
      <HeadButton primary why={hint} busy={!!pending} onClick={done}>
        Done
      </HeadButton>
      <ConfirmDialog
        open={!!asking}
        title={`Did you move ${infrastructure?.find((i) => i.id === asking?.left[0])?.spec.name ?? 'it'} in the house?`}
        action="Yes, it moved"
        onConfirm={() => answer(true)}
        other={{ label: 'No, I corrected the map', onClick: () => answer(false) }}
        onCancel={() => setAsking(undefined)}
      >
        If it moved, its measurements are removed.
      </ConfirmDialog>
    </>
  )
}

/** Turns the fisheye on or off: a grid, bulging and blue while it is on. */
function FisheyeToggle({ on, onChange }: { on: boolean; onChange: (on: boolean) => void }) {
  return (
    <button
      type="button"
      aria-label="Fisheye"
      title="Fisheye"
      aria-pressed={on}
      onClick={() => onChange(!on)}
      className={cx('flex size-11 shrink-0 items-center justify-center rounded-full shadow-md', on ? 'bg-blue-100 text-blue-700 active:bg-blue-200' : 'bg-white text-slate-700 active:bg-slate-50')}
    >
      <svg viewBox="0 0 24 24" className="size-5" fill="none" stroke="currentColor" strokeWidth={2} strokeLinejoin="round" aria-hidden="true">
        <path d={on ? 'M4.5 4.5q7.5-3.5 15 0q3.5 7.5 0 15q-7.5 3.5-15 0q-3.5-7.5 0-15zM9 3q-1.5 9 0 18M15 3q1.5 9 0 18M3 9q9-1.5 18 0M3 15q9 1.5 18 0' : 'M4 4h16v16H4zM9.3 4v16M14.7 4v16M4 9.3h16M4 14.7h16'} />
      </svg>
    </button>
  )
}

/** A button beside the funnel; `why` a tap does nothing now, if it doesn't. */
function HeadButton({ onClick, primary, why, busy, children }: { onClick: () => void; primary?: boolean; why?: string; busy?: boolean; children: ReactNode }) {
  return (
    <button
      type="button"
      {...blocked(why)}
      aria-busy={busy || undefined}
      onClick={onClick}
      className={cx('flex min-h-11 items-center gap-2 rounded-full px-4 font-semibold shadow-md', primary ? (why ? 'bg-slate-300 text-white' : 'bg-blue-600 text-white active:bg-blue-700') : 'bg-white text-blue-600 active:bg-slate-50')}
    >
      {children}
      {busy && <Spinner />}
    </button>
  )
}

/** Whether the internet is reachable, over the cable or a phone. */
const internet = (wan: Wan): Reach => {
  const there = internetThere(wan)
  return there === undefined ? 'unknown' : state(there)
}

const state = (reachable: boolean): Reach => (reachable ? 'reachable' : 'unreachable')
