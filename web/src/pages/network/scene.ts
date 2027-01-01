// What the network map draws on screen, worked out from where everything sits (layout.ts) and the
// focus (plain logic, no drawing), as the #161 prototype settled:
//
// - **Interfaces.** A hub has a numbered interface circle on its rim for each port in use, in the
//   direction of what that port leads to as the screen draws it, nudged apart where two would collide
//   (`spread`). An unused port has none: it leads nowhere, so it has no direction to sit in. A line
//   ends at its interface, or, where the appliance can't tell the port (or on Wi-Fi), at the rim
//   facing the line; at a device, at its centre.
// - **Lines.** As thick as the speed the cable runs at, by the focus's size where it runs; orange where
//   an open anomaly is, green for the internet connection in use, red for one with no internet and blue for one that waits (#507), Wi-Fi light blue, a cable grey; faded to an offline device,
//   and greyed to a switch or an access point that waits for trust (`greyed`, #175). A device on the
//   network in several places at once has a line from each (#256), keyed by `elsewhereKey`.
// - **Badges.** A Wi-Fi device's signal and a slow cable's speed go on a free stretch of their line:
//   from the item at its end outwards, the first spot where the badge covers no icon, disc, name or
//   group mark and nothing covers it (`placeBadge`). Where there is none, it is left out.
// - **What is on another level** of the home (`faded`, #519) is faint, its line too, which has no badge.
// - **Labels.** A device's name and group mark show while it is drawn at half its size or more; a
//   hub's name while it is the selected one or at 0.42 or more; the Internet's above 0.45.
import { badged, lens, type Drawn, type Lens, type Placed, type Pt } from './layout'
import { IFACE, ICON, isHub, lineColour, lineWidth, shapeOf, slotOf, type Shape } from './shapes'
import type { Attach, Node } from './tree'

/** An interface circle: a port in use, or the router's USB with a phone on it, on a hub's rim, from its centre at full size. */
export type Iface = { port: number; usb: boolean; x: number; y: number; attention: boolean; down: boolean }

/** A box, from an item's centre at full size, or on screen. */
export type Box = { x0: number; x1: number; y0: number; y1: number }

/** Text's rough width, for keeping badges off it and centring what sits next to it. */
export const textWidth = (text: string, size: number, bold = false) => [...text].length * size * (bold ? 0.6 : 0.55)

/** How far below a hub's centre its name goes: under its interfaces. */
export const labelDrop = (shape: Shape) => shape.h / 2 + (shape.round !== undefined ? IFACE : 0)

/** Where a hub's labels sit, from its centre: its name (with the dot before it), and the quiet mark under it. */
export const HUB_LABEL = { size: 12, name: 17, mark: 30, dot: 10 }
/** Where a device's labels sit, from its centre: its name, and its group's mark under it. */
export const DEVICE_LABEL = { size: 11.5, name: 35, mark: 47 }
/** A quiet mark's type size: a device's access group, or the group of a switch or an access point apart. */
export const MARK = 9.5

/** A quiet mark: the access group's icon (drawn as `GroupIcon` draws it, by the group's id) and words after it, its name and, for a device on its way to the group's subnet, that it moves; orange (`warn`) for a device still on an old IP (#321), and that it is; of a phone on the router's USB no icon, and whether its internet is used (#507). */
export type Mark = { group?: string; text: string; warn?: boolean }

/** A quiet mark's width: its icon, a gap, its words. */
export const markWidth = (mark: Mark) => (mark.group ? MARK + 2 : 0) + textWidth(mark.text, MARK)

/**
 * What a hub's label says on the map: its name; an inferred switch's how many devices are behind it
 * ("2 devices"), as the port it is on shows on the interface it hangs off, so a long name such as
 * "Inferred switch on port 3 of Hall switch" doesn't lie over its neighbours. Its sheet has its name.
 */
export function hubLabel(node: Node): string {
  if (node.kind !== 'inferred_switch') return node.name
  const n = node.children.length + (node.alsoHere ?? 0)
  return n === 1 ? '1 device' : `${n} devices`
}

/** Whether a hub's name has the dot before it that says whether it is reachable: all but an inferred switch, which nobody has seen. */
export const dotted = (node: Node) => node.kind !== 'inferred_switch'

/** Where a hub's labels sit, from its centre, at full size. */
export function hubLabelBox(node: Node, shape: Shape, mark?: Mark): Box {
  const y = labelDrop(shape)
  const w = Math.max(textWidth(hubLabel(node), HUB_LABEL.size, true) + (dotted(node) ? HUB_LABEL.dot * 2 : 0), mark ? markWidth(mark) + 4 : 0)
  return { x0: -w / 2, x1: w / 2, y0: y + 6, y1: y + (mark ? HUB_LABEL.mark + 3 : HUB_LABEL.name + 3) }
}

/** A device's icon, then (when its labels show) its name and its group's mark under it. */
export function deviceBoxes(node: Node, labels: boolean, mark?: Mark): Box[] {
  const icon = { x0: -ICON, x1: ICON, y0: -ICON, y1: ICON }
  if (!labels) return [icon]
  const w = Math.max(textWidth(node.name, DEVICE_LABEL.size, true), mark ? markWidth(mark) + 4 : 0)
  return [icon, { x0: -w / 2, x1: w / 2, y0: 23, y1: 50 }]
}

/** Something on screen a badge must not touch: a box, or a disc. */
export type Obstacle = Box | { cx: number; cy: number; r: number }

function overlaps(r: Box, o: Obstacle): boolean {
  if ('r' in o) {
    const dx = o.cx - Math.max(r.x0, Math.min(o.cx, r.x1))
    const dy = o.cy - Math.max(r.y0, Math.min(o.cy, r.y1))
    return dx * dx + dy * dy < o.r * o.r
  }
  return r.x0 < o.x1 && o.x0 < r.x1 && r.y0 < o.y1 && o.y0 < r.y1
}

/**
 * Interface angles nudged apart until no two are closer than `gap`, each moving as little as it can;
 * where they can't all keep `gap`, evenly round. By port.
 */
export function spread(wants: { port: number; angle: number }[], gap: number): Map<number, number> {
  const list = wants.map((w) => ({ ...w })).sort((a, b) => a.angle - b.angle)
  const n = list.length
  const g = Math.min(gap, (2 * Math.PI) / Math.max(1, n))
  for (let k = 0; k < 40 && n > 1; k++) {
    let moved = false
    for (let i = 0; i < n; i++) {
      const a = list[i]
      const b = list[(i + 1) % n]
      const d = b.angle - a.angle + (i === n - 1 ? 2 * Math.PI : 0)
      if (d < g - 1e-6) {
        a.angle -= (g - d) / 2
        b.angle += (g - d) / 2
        moved = true
      }
    }
    if (!moved) break
  }
  return new Map(list.map((w) => [w.port, w.angle]))
}

/**
 * Where a badge `half` (its half width and height) goes on the line from `to` (the item at its end) to
 * `from`: the first spot, from `to` outwards, where it touches none of `keepOff`; `undefined` where the
 * line has none.
 */
export function placeBadge(from: Pt, to: Pt, half: { w: number; h: number }, keepOff: readonly Obstacle[]): Box | undefined {
  const len = Math.hypot(from.x - to.x, from.y - to.y)
  const ux = (from.x - to.x) / (len || 1)
  const uy = (from.y - to.y) / (len || 1)
  for (let d = 0; d <= len; d += 1.5) {
    const x = to.x + ux * d
    const y = to.y + uy * d
    const rect = { x0: x - half.w, x1: x + half.w, y0: y - half.h, y1: y + half.h }
    if (!keepOff.some((o) => overlaps(rect, o))) return rect
  }
  return undefined
}

/** A badge's half size at full size: the signal's (bars and dBm) a little wider than a speed's. */
export const BADGE = { unknown: { w: 9, h: 9 }, signal: { w: 25, h: 9 }, speed: { w: 20, h: 9 } }

export type HubDrawn = { placed: Placed; at: Drawn; shape: Shape; ifaces: Iface[]; selected: boolean; labels: boolean; faded: boolean }
export type DeviceDrawn = { placed: Placed; at: Drawn; labels: boolean; faded: boolean }
/** A line to the item `key`, from its parent; `k` its size where it runs, `scale` at its end. */
export type LineDrawn = { key: string; from: Pt; to: Pt; stroke: string; width: number; opacity: number; greyed: boolean; attach: Attach; k: number; scale: number }
/** A badge on the line to the item `key`: its centre on screen and its size, and what it says. */
export type BadgeDrawn = { x: number; y: number; k: number; unknown?: boolean; signal?: number; speed?: number }

/** The key of a device's line from another place it is on (#256), and of the badge on it. */
export const elsewhereKey = (device: Node, parent: Node) => `${device.key}@${parent.key}`

export type Scene = {
  lines: LineDrawn[]
  hubs: HubDrawn[]
  devices: DeviceDrawn[]
  internet?: DeviceDrawn
  /** By the key of the item at the line's end. */
  badges: Map<string, BadgeDrawn>
}

export type SceneInput = {
  /** Where everything sits (layout.ts). */
  placed: Map<string, Placed>
  /** Where each is now, gliding to `placed`: only these are drawn. */
  at: Map<string, Pt>
  view: Lens
  /** The selected hub, by key. */
  selected: string
  /** The quiet mark under an item's name, if any: a device's access group, or a group a switch or an access point is apart in. */
  mark: (node: Node) => Mark | undefined
  /** The items on another level, by key. */
  faded?: ReadonlySet<string>
}

/** How faint what is on another level is. */
export const FADED = 0.3

export function scene({ placed, at, view, selected, mark, faded = new Set() }: SceneInput): Scene {
  const list = [...placed.values()].filter((p) => at.has(p.node.key))
  const screen = new Map(list.map((p) => [p.node.key, lens(view, at.get(p.node.key)!)]))
  const shapes = new Map(list.map((p) => [p.node.key, shapeOf(p.node, !p.parent)]))

  // Interfaces: each round hub's ports in use, each on the rim in the direction of what it leads to
  // (as the screen draws it), nudged apart where two would collide.
  const wants = new Map<string, { port: number; angle: number }[]>()
  const want = (hub: string, port: number | undefined, towards: string) => {
    const c = screen.get(hub)
    const t = screen.get(towards)
    if (port === undefined || !c || !t || shapes.get(hub)?.round === undefined) return
    wants.set(hub, [...(wants.get(hub) ?? []), { port, angle: Math.atan2(t.y - c.y, t.x - c.x) }])
  }
  for (const p of list) {
    for (const e of p.node.elsewhere ?? []) want(e.parent.key, e.attach.port, p.node.key)
    if (!p.parent || !p.attach) continue
    want(p.parent.key, slotOf(p.attach), p.node.key)
    want(p.node.key, p.attach.uplink, p.parent.key)
  }
  const angles = new Map([...wants].map(([key, w]) => [key, spread(w, 2 * Math.asin(Math.min(1, (IFACE + 1.5) / shapes.get(key)!.round!)))]))

  /** Where a line ends at an item: its interface, or the rim facing the line, on a hub; a device's centre. */
  const end = (p: Placed, port: number | undefined, towards: Pt): Drawn => {
    const s = screen.get(p.node.key)!
    if (!isHub(p.node)) return s
    const shape = shapes.get(p.node.key)!
    const r = shape.round ?? shape.w / 2
    const a = (port !== undefined ? angles.get(p.node.key)?.get(port) : undefined) ?? Math.atan2(towards.y - s.y, towards.x - s.x)
    return { x: s.x + Math.cos(a) * r * s.scale, y: s.y + Math.sin(a) * r * s.scale, scale: s.scale }
  }

  const opacity = (p: Placed) => (p.node.kind === 'device' && !p.node.online ? 0.45 : 1) * (faded.has(p.node.key) ? FADED : 1)
  const lines: LineDrawn[] = []
  for (const p of list) {
    const parent = p.parent && placed.get(p.parent.key)
    if (!parent || !p.attach || !screen.has(parent.node.key)) continue
    const a = p.attach
    const from = end(parent, slotOf(a), screen.get(p.node.key)!)
    const to = end(p, a.uplink, screen.get(parent.node.key)!)
    const k = (from.scale + to.scale) / 2
    lines.push({ key: p.node.key, from, to, k, scale: to.scale, stroke: lineColour(a), width: Math.max(1, lineWidth(a) * k), opacity: opacity(p), greyed: !!p.node.dim, attach: a })
    // A device's lines from its other places (#256).
    for (const e of p.node.elsewhere ?? []) {
      const there = placed.get(e.parent.key)
      if (!there || !screen.has(there.node.key)) continue
      const eFrom = end(there, e.attach.port, screen.get(p.node.key)!)
      const eTo = end(p, undefined, screen.get(there.node.key)!)
      const ek = (eFrom.scale + eTo.scale) / 2
      lines.push({ key: elsewhereKey(p.node, e.parent), from: eFrom, to: eTo, k: ek, scale: eTo.scale, stroke: lineColour(e.attach), width: Math.max(1, lineWidth(e.attach) * ek), opacity: opacity(p), greyed: !!e.cut, attach: e.attach })
    }
  }

  const hubs: HubDrawn[] = list
    .filter((p) => isHub(p.node))
    .map((p) => {
      const s = screen.get(p.node.key)!
      const shape = shapes.get(p.node.key)!
      const r = shape.round
      const portAttention = (port: number) => p.node.ports.some((q) => q.port === port && q.attention) || p.node.children.some((c) => slotOf(c) === port && !!c.attention)
      const down = (port: number) => p.node.children.some((c) => slotOf(c) === port && !!c.down) || (!!p.node.internetDown && (p.node.internet?.usb === port || p.node.ports.some((q) => q.port === port && q.wan)))
      const usb = new Set([p.node.internet?.usb, ...p.node.children.map((c) => c.usb)])
      const ifaces = r === undefined ? [] : [...(angles.get(p.node.key) ?? [])].map(([port, a]) => ({ port, usb: usb.has(port), x: Math.cos(a) * r, y: Math.sin(a) * r, attention: portAttention(port), down: down(port) }))
      const isSelected = p.node.key === selected
      return { placed: p, at: s, shape, ifaces, selected: isSelected, labels: isSelected || s.scale >= 0.42, faded: faded.has(p.node.key) }
    })
  const devices: DeviceDrawn[] = list.filter((p) => p.node.kind === 'device' || p.node.kind === 'phone').map((p) => ({ placed: p, at: screen.get(p.node.key)!, labels: screen.get(p.node.key)!.scale >= 0.5, faded: faded.has(p.node.key) }))
  const internetPlaced = list.find((p) => p.node.kind === 'internet')
  const internet = internetPlaced && { placed: internetPlaced, at: screen.get(internetPlaced.node.key)!, labels: screen.get(internetPlaced.node.key)!.scale > 0.45, faded: faded.has(internetPlaced.node.key) }

  // Everything a badge must keep off, on screen: every icon, disc, name and group mark.
  const keepOff: Obstacle[] = []
  const boxAt = (s: Drawn, b: Box): Box => ({ x0: s.x + b.x0 * s.scale, x1: s.x + b.x1 * s.scale, y0: s.y + b.y0 * s.scale, y1: s.y + b.y1 * s.scale })
  for (const d of devices) for (const b of deviceBoxes(d.placed.node, d.labels, mark(d.placed.node))) keepOff.push(boxAt(d.at, b))
  if (internet) {
    keepOff.push({ cx: internet.at.x, cy: internet.at.y, r: ICON * internet.at.scale })
    const via = internetPlaced!.node.via
    const w = Math.max(72, via ? markWidth({ text: via }) + 4 : 0)
    if (internet.labels) keepOff.push(boxAt(internet.at, { x0: -w / 2, x1: w / 2, y0: 23, y1: via ? 50 : 38 }))
  }
  for (const h of hubs) {
    keepOff.push({ cx: h.at.x, cy: h.at.y, r: ((h.shape.round ?? h.shape.w / 2) + IFACE + 2) * h.at.scale })
    if (h.labels) keepOff.push(boxAt(h.at, hubLabelBox(h.placed.node, h.shape, mark(h.placed.node))))
  }
  const badges = new Map<string, BadgeDrawn>()
  for (const l of lines) {
    if (!badged(l.attach) || l.scale < 0.5 || faded.has(l.key.split('@')[0])) continue
    const signal = l.attach.wifi ? l.attach.signal : undefined
    const speed = signal === undefined ? l.attach.speed : undefined
    const k = Math.min(1, l.k)
    const size = l.attach.unknown ? BADGE.unknown : signal !== undefined ? BADGE.signal : BADGE.speed
    const rect = placeBadge(l.from, l.to, { w: size.w * k + 2, h: size.h * k + 2 }, keepOff)
    if (!rect) continue
    keepOff.push(rect)
    badges.set(l.key, { x: (rect.x0 + rect.x1) / 2, y: (rect.y0 + rect.y1) / 2, k, unknown: l.attach.unknown, signal, speed })
  }

  return { lines, hubs, devices, internet, badges }
}
