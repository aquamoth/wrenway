// How an item of infrastructure looks in the wiring scheme (shapes.ts has where its ports sit): a
// panel of its ports in its model's look (models.ts), the router's WAN port apart from the rest; an
// access point as a round unit; a switch the appliance hasn't read plainly; an inferred switch with
// a dashed outline, since nobody has seen it. Ports with something on them are coloured: the WAN's
// blue, the uplink's light blue, any other green. An anomaly the owner hasn't accepted turns what it
// is on orange, needing attention: the item's outline, or its port.
import { lookOf, PLAIN } from './models'
import type { Node } from './scheme'
import { ATTENTION, PORT, type Shape } from './shapes'

const FILL = { wan: '#3b82f6', uplink: '#38bdf8', linked: '#10b981', attention: ATTENTION }

/** Which of an item's ports are in use, and how: the WAN's, its uplink, or one with something on it; or one with an open anomaly. */
function used(node: Node, uplink: number | undefined): Map<number, keyof typeof FILL> {
  const ports = new Map<number, keyof typeof FILL>()
  for (const a of node.children) if (a.port !== undefined) ports.set(a.port, 'linked')
  if (uplink !== undefined) ports.set(uplink, 'uplink')
  for (const p of node.ports) if (p.wan) ports.set(p.port, 'wan')
  for (const p of node.ports) if (p.attention) ports.set(p.port, 'attention')
  return ports
}

export function ItemArt({ node, shape, scale, uplink }: { node: Node; shape: Shape; scale: number; uplink?: number }) {
  const { w, h } = shape
  const look = lookOf(node)
  // An open anomaly on the item itself outlines it orange.
  const stroke = node.attention ? ATTENTION : look.stroke
  const strokeWidth = node.attention ? 2 : 1
  let body
  if (shape.boxes.length) {
    const ports = used(node, uplink)
    const wan = shape.boxes.find((b) => b.wan)
    body = (
      <>
        <rect x={0.5} y={0.5} width={w - 1} height={h - 1} rx={look.rounded} fill={look.body} stroke={stroke} strokeWidth={strokeWidth} />
        {wan && <line x1={wan.x + PORT + 6} x2={wan.x + PORT + 6} y1={4} y2={h - 4} stroke={look.label} strokeOpacity={0.4} />}
        {shape.boxes.map((b) => {
          const state = ports.get(b.port)
          return (
            <g key={b.port}>
              <rect x={b.x} y={b.y} width={PORT} height={PORT} rx={2} fill={state ? FILL[state] : look.port} />
              <text x={b.x + PORT / 2} y={b.y + PORT / 2 + 3} textAnchor="middle" fontSize={8} fill={state ? 'white' : look.label} fillOpacity={state ? 1 : 0.6}>
                {b.wan ? 'W' : b.port}
              </text>
            </g>
          )
        })}
      </>
    )
  } else if (node.kind === 'access_point') {
    body = (
      <>
        <circle cx={w / 2} cy={h / 2} r={w / 2 - 0.5} fill="white" stroke={stroke} strokeWidth={strokeWidth} />
        <circle cx={w / 2} cy={h / 2} r={w / 2 - 8} fill="none" stroke="#38bdf8" strokeWidth={3} />
      </>
    )
  } else {
    const inferred = node.kind === 'inferred_switch'
    body = (
      <>
        <rect x={0.5} y={0.5} width={w - 1} height={h - 1} rx={inferred ? h / 2 : look.rounded} fill={inferred ? PLAIN.body : look.body} stroke={node.attention ? ATTENTION : PLAIN.stroke} strokeWidth={strokeWidth} strokeDasharray={inferred ? '4 3' : undefined} />
        <text x={w / 2} y={h / 2 + 5} textAnchor="middle" fontSize={14}>{node.kind === 'appliance' ? '📦' : '🔀'}</text>
      </>
    )
  }
  return (
    <svg width={w * scale} height={h * scale} viewBox={`0 0 ${w} ${h}`} aria-hidden="true" className="block overflow-visible">
      {body}
    </svg>
  )
}

