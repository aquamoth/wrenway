// The shape of each item in the wiring scheme, at its natural size (plain logic, no drawing): how big
// it is, where its ports sit, where a cable from above lands on it (its uplink), and where the
// cables to what hangs off it leave (its outlets). The layout (layout.ts) places and scales shapes;
// the drawing (Drawing.tsx) draws them.
//
// - **A panel** (the router, a switch whose ports the appliance knows) has its ports in a row, or two
//   (odd above, even below, as on a switch's front), and its cables in and out leave from the edge of
//   the port. The router's WAN port sits first, apart from the LAN ports: the Internet comes in on
//   one side, the household leaves on the other. Whatever is on no port leaves from a short stretch
//   of body after the last port.
// - **Anything else** (an access point, a switch the appliance hasn't read, an inferred switch) is a
//   plain body: cables land on its top's middle, and leave along its bottom.
// - **A device** is its icon, with its name and access group under it; its cable lands on the icon.
import { lookOf } from './models'
import type { Attach, Node } from './scheme'

export type Point = { x: number; y: number }

/** A port's size, and from one port to the next. */
export const PORT = 14
const PITCH = 18
const PAD = 8
/** How far a top-row port's cable leaves left of the port's middle, and a bottom-row one's right, so ports above one another keep their cables apart. */
const ROW_OFFSET = 3
/** The room after a router's WAN port, in ports. */
const WAN_GAP = 0.7

/** A device: as wide as its name may be, and as tall as its icon, its name and its access group's pill. */
export const DEVICE = { w: 84, h: 70, iconTop: 4 }

export type PortBox = { port: number; x: number; y: number; wan: boolean }

export type Shape = {
  w: number
  h: number
  /** A panel's ports, each a square at its top-left corner. */
  boxes: PortBox[]
  /** Where a cable from above lands: the top of its uplink port, or the top's middle. */
  uplink: (port?: number) => Point
  /** Where the cable to each child leaves, in the children's order: the bottom of its port, or along the bottom. */
  outlets: (children: readonly Attach[]) => Point[]
}

/** Whether an item is drawn as a panel of its ports. */
export const isPanel = (node: Node) => (node.kind === 'appliance' || node.kind === 'switch') && node.ports.length > 0

export function shapeOf(node: Node): Shape {
  if (node.kind === 'device') {
    return { w: DEVICE.w, h: DEVICE.h, boxes: [], uplink: () => ({ x: DEVICE.w / 2, y: DEVICE.iconTop }), outlets: () => [] }
  }
  if (isPanel(node)) return panel(node)
  const [w, h] = node.kind === 'access_point' ? [44, 44] : node.kind === 'appliance' ? [96, 32] : [64, 30]
  return {
    w,
    h,
    boxes: [],
    uplink: () => ({ x: w / 2, y: 0 }),
    outlets: (children) => children.map((_, k) => ({ x: 6 + ((w - 12) * (k + 1)) / (children.length + 1), y: h })),
  }
}

function panel(node: Node): Shape {
  const wan = node.kind === 'appliance' ? node.ports.filter((p) => p.wan) : []
  const lan = node.ports.filter((p) => !wan.includes(p)).sort((a, b) => a.port - b.port)
  const rows = lookOf(node).rows ?? (lan.length > 8 ? 2 : 1)
  // Each port's column and row; the WAN's first, then a gap.
  const cells = [...wan.map((p) => ({ p, col: 0, row: 0 })), ...lan.map((p, i) => ({ p, col: (wan.length ? 1 + WAN_GAP : 0) + Math.floor(i / rows), row: i % rows }))]
  const cols = Math.max(0, ...cells.map((c) => c.col)) + 1
  const ports = cols * PITCH - (PITCH - PORT)
  const tail = node.children.some((a) => !onPanel(a, cells.map((c) => c.p.port))) ? 14 : 0
  const w = ports + 2 * PAD + tail
  const h = rows * PITCH - (PITCH - PORT) + 2 * PAD
  const boxes = cells.map(({ p, col, row }) => ({ port: p.port, wan: p.wan, x: PAD + col * PITCH, y: PAD + row * PITCH }))
  const cell = new Map(cells.map((c, i) => [c.p.port, { box: boxes[i], row: c.row }]))
  const middle = (b: PortBox) => b.x + PORT / 2
  return {
    w,
    h,
    boxes,
    uplink: (port) => {
      const at = port === undefined ? undefined : cell.get(port)
      return at ? { x: middle(at.box), y: 0 } : { x: w / 2, y: 0 }
    },
    outlets: (children) => {
      const loose = children.filter((a) => !cell.has(a.port ?? NaN))
      const from = PAD + ports + 3
      const span = w - 3 - from
      return children.map((a) => {
        const at = cell.get(a.port ?? NaN)
        if (at) return { x: middle(at.box) + (rows === 2 ? (at.row === 0 ? -ROW_OFFSET : ROW_OFFSET) : 0), y: h }
        return { x: from + (span * (loose.indexOf(a) + 1)) / (loose.length + 1), y: h }
      })
    },
  }
}

const onPanel = (a: Attach, ports: number[]) => a.port !== undefined && ports.includes(a.port)

/** How thick a cable is drawn, by the speed it runs at: 100 Mbit/s thin, 1 Gbit/s, 2.5 Gbit/s, 10 Gbit/s thickest; Wi-Fi and an unknown speed as plain. */
export function cableWidth(speed: number | undefined, wifi = false): number {
  if (wifi || !speed) return 2
  return speed >= 10000 ? 6.5 : speed >= 2500 ? 5 : speed >= 1000 ? 3 : 1.5
}

/** Orange, needing attention (docs/design/interaction.md, Colour): what an open anomaly is on. */
export const ATTENTION = '#f97316'

/** Blue: the Internet's cable, and the Wi-Fi from an access point to its devices. */
export const BLUE = '#3b82f6'

/** A cable's colour: orange where an open anomaly is, blue for the Internet's or on Wi-Fi (solid, as every cable, #166), grey on a wire. */
export function cableColour(attach: Attach | undefined, internet = false): string {
  if (attach?.attention) return ATTENTION
  return internet || attach?.wifi ? BLUE : '#94a3b8'
}
