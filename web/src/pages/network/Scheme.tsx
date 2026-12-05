// The wiring scheme on the Network tab, drawn from its layout (layout.ts) at the width it is given:
// the cables underneath, each as thick as the speed it runs at (Wi-Fi dotted, one leaving a port with
// an open anomaly orange), and over them every item as a list, so each is a control of its own:
//
// - the Internet, above the router, and every switch and access point, each with the dot that says
//   whether it is reachable before its name (ReachDot), the name on the page's own grey, so a
//   cable running down to the item passes behind it; one the router found that nobody trusted yet has
//   the Untrusted pill after its name, and a tap on it opens its sheet, to set it up (#164);
// - the item in focus, drawn large, which opens its sheet; what it hangs off, above it, and each
//   neighbour of infrastructure below it, which the scheme moves to;
// - a neighbour's fold, right of it: +N while its own neighbours are folded away, − while they show;
// - each device as its icon, its name and its access group's pill, which opens its sheet; faded
//   while it is offline; on Wi-Fi, its signal on its wire just above its icon (SignalBadge).
// - a slow cable's speed on its wire, orange (SpeedBadge): just above a device's icon, or on the run
//   across to a switch's uplink.
//
// It is laid out for a phone's width; on a wider screen it keeps to 36rem, so its cables don't run
// across a whole laptop window.
import { useLayoutEffect, useRef, useState } from 'react'
import { GroupPill } from '../../groups/GroupPill'
import { cx } from '../../ui/cx'
import { DEVICE_ICON } from '../../devices/icon'
import { ItemArt } from './ItemArt'
import { FOLD, INTERNET, LABEL, layout, type Cable, type Placed } from './layout'
import { ReachDot, type Reach } from './ReachDot'
import { SignalBadge } from './SignalBadge'
import { SpeedBadge } from './SpeedBadge'
import type { Attach, Node } from './scheme'
import { ATTENTION, cableWidth } from './shapes'

export type SchemeProps = {
  focus: Node
  up?: { parent: Node; attach: Attach }
  open: ReadonlySet<string>
  /** Whether the Internet, and each item of infrastructure, is reachable. */
  internet: Reach
  reach: (node: Node) => Reach
  /** A tap on the item in focus, on a neighbour of infrastructure, or on a device. */
  onItem: (node: Node) => void
  onMove: (node: Node) => void
  onDevice: (node: Node) => void
  onFold: (node: Node) => void
}

export function Scheme(props: SchemeProps) {
  const box = useRef<HTMLDivElement>(null)
  const width = useWidth(box)
  const l = layout(props.focus, props.up, props.open, width)
  return (
    <div ref={box} className="relative max-w-xl" style={{ height: l.height }}>
      <svg width={l.width} height={l.height} aria-hidden="true" className="absolute inset-0">
        {l.cables.map((c) => (
          <CableLine key={`${c.from}-${c.to}`} cable={c} />
        ))}
      </svg>
      <ul aria-label="Network" className="absolute inset-0">
        {l.internet && (
          <li className="absolute flex w-32 flex-col items-center" style={{ left: l.internet.x + INTERNET / 2 - 64, top: l.internet.y - LABEL }}>
            <span className="flex h-5 items-center gap-1.5 text-xs font-semibold">
              <ReachDot reach={props.internet} />
              Internet
            </span>
            <span className="flex size-9 items-center justify-center rounded-full border border-sky-400 bg-sky-100 text-lg" aria-hidden="true">🌐</span>
          </li>
        )}
        {l.placed.map((p) => (p.node.kind === 'device' ? <DeviceItem key={p.node.key} placed={p} onOpen={() => props.onDevice(p.node)} /> : <InfrastructureItem key={p.node.key} placed={p} {...props} />))}
      </ul>
      {l.cables.map((c) => c.badge && c.attach?.speed !== undefined && <SpeedBadge key={`speed-${c.to}`} at={c.badge} mbps={c.attach.speed} />)}
    </div>
  )
}

function CableLine({ cable }: { cable: Cable }) {
  const { attach } = cable
  const wifi = !!attach?.wifi
  const stroke = attach?.attention ? ATTENTION : cable.from === 'internet' ? '#3b82f6' : wifi ? '#38bdf8' : '#94a3b8'
  return (
    <polyline
      points={cable.points.map((p) => `${p.x},${p.y}`).join(' ')}
      fill="none"
      stroke={stroke}
      strokeWidth={cableWidth(attach?.speed, wifi)}
      strokeDasharray={wifi ? '2 4' : undefined}
      strokeLinejoin="round"
      strokeOpacity={attach?.item.kind === 'device' && !attach.item.online ? 0.5 : 1}
    />
  )
}

function InfrastructureItem({ placed, reach, onItem, onMove, onFold }: { placed: Placed } & SchemeProps) {
  const { node, shape, scale, role } = placed
  const focus = role === 'focus'
  // One nobody trusted yet has nothing on it to move to: a tap opens its sheet, to set it up.
  const tap = () => (focus || node.untrusted ? onItem(node) : onMove(node))
  return (
    <li className={cx('absolute', role === 'up' && 'opacity-70')} style={{ left: placed.x, top: placed.y - LABEL }}>
      {/* The item is the button: its name and its drawing, as wide as its drawing, its name running on
          past it where it is longer. The dot is no part of it: a state of its own. */}
      <button type="button" onClick={tap} className="block rounded-lg text-left active:bg-slate-900/5" style={{ width: shape.w * scale }}>
        <span className={cx('flex h-5 w-max max-w-56 items-center gap-1 bg-slate-100 pr-1 pl-4 leading-5', focus ? 'text-sm font-bold' : 'text-xs font-semibold')}>
          <span className="truncate">{node.name}</span>
          {node.untrusted && <GroupPill id="untrusted" small />}
        </span>
        <ItemArt node={node} shape={shape} scale={scale} uplink={placed.attach?.uplink} />
      </button>
      <span className="pointer-events-none absolute top-[5px] left-0.5 flex">
        <ReachDot reach={reach(node)} />
      </span>
      {placed.fold && (
        <button
          type="button"
          onClick={() => onFold(node)}
          aria-expanded={placed.fold === 'unfolded'}
          aria-label={`${placed.fold === 'folded' ? 'Show' : 'Hide'} what's on ${node.name}`}
          className="absolute z-10 flex items-center justify-center rounded-full border border-slate-400 bg-white text-xs font-medium text-slate-700"
          style={{ left: shape.w * scale + FOLD.gap, top: LABEL + (shape.h * scale - FOLD.size) / 2, width: FOLD.size, height: FOLD.size }}
        >
          {placed.fold === 'folded' ? `+${node.children.length}` : '−'}
        </button>
      )}
    </li>
  )
}

function DeviceItem({ placed, onOpen }: { placed: Placed; onOpen: () => void }) {
  const { node } = placed
  return (
    <li className="absolute" style={{ left: placed.x, top: placed.y, width: placed.shape.w }}>
      <button type="button" onClick={onOpen} className={cx('flex w-full flex-col items-center rounded-lg pb-0.5 active:bg-slate-900/5', !node.online && 'opacity-50')}>
        <span className="text-2xl leading-8" aria-hidden="true">{DEVICE_ICON}</span>
        <span className="w-full truncate text-center text-[11px] leading-4">{node.name}</span>
        <GroupPill id={node.group ?? ''} small />
        {placed.attach?.signal !== undefined && <SignalBadge dbm={placed.attach.signal} />}
      </button>
    </li>
  )
}

/** The width an element has, followed as it changes: a phone's, turned, or a laptop's window. */
function useWidth(ref: React.RefObject<HTMLElement | null>): number {
  const [width, setWidth] = useState(358)
  useLayoutEffect(() => {
    const element = ref.current
    if (!element) return
    setWidth(Math.floor(element.getBoundingClientRect().width))
    const observer = new ResizeObserver(([entry]) => setWidth(Math.floor(entry.contentRect.width)))
    observer.observe(element)
    return () => observer.disconnect()
  }, [ref])
  return width
}
