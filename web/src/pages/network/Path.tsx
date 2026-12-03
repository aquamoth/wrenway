// The way from the router to the item in focus, above the wiring scheme: each item on the way a
// text button that moves the scheme back to it, and the item in focus last, plain. At the router it
// is the router alone, so the scheme never moves down when the owner walks into a switch.
import { Fragment } from 'react'
import type { Node } from './scheme'

export function Path({ path, onMove }: { path: Node[]; onMove: (node: Node) => void }) {
  return (
    <nav aria-label="Path" className="flex min-h-6 flex-wrap items-center gap-1 pb-2 text-sm">
      {path.map((node, i) => (
        <Fragment key={node.key}>
          {i > 0 && <span className="text-slate-400" aria-hidden="true">›</span>}
          {i === path.length - 1 ? (
            <span aria-current="location" className="font-semibold">{node.name}</span>
          ) : (
            <button type="button" onClick={() => onMove(node)} className="text-blue-600">{node.name}</button>
          )}
        </Fragment>
      ))}
    </nav>
  )
}
