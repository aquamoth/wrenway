// The bars and squares of a chart, each to be pointed at, tapped and reached by keyboard: one tab stop
// for them all, and the arrow keys from one to the next. The one that is on is the one whose tip shows:
// under the pointer until it leaves, under the finger until a tap elsewhere or the page scrolls with it,
// or with the focus.
import { useEffect, useRef, useState, type KeyboardEvent, type PointerEvent, type RefObject } from 'react'

export type Cell = { row: number; column: number }

const same = (a: Cell | null, b: Cell | null) => a?.row === b?.row && a?.column === b?.column

/** `at`: which cell is at a place in the drawing; `there`: whether there is such a cell. */
export function useCells(svg: RefObject<SVGSVGElement | null>, at: (x: number, y: number) => Cell | null, there: (cell: Cell) => boolean, first: Cell) {
  const [on, setOn] = useState<Cell | null>(null)
  const [stop, setStop] = useState<Cell>(first)
  const touched = useRef(false)

  // A finger that lifts leaves the tip, until it taps elsewhere.
  useEffect(() => {
    if (!on) return
    const away = (e: Event) => {
      if (!svg.current?.contains(e.target as Node)) setOn(null)
    }
    document.addEventListener('pointerdown', away)
    return () => document.removeEventListener('pointerdown', away)
  }, [on, svg])

  const point = (e: PointerEvent) => {
    touched.current = e.pointerType !== 'mouse'
    const box = svg.current!.getBoundingClientRect()
    const cell = at(e.clientX - box.left, e.clientY - box.top)
    setOn((was) => (same(was, cell) ? was : cell))
  }
  const tabStop = there(stop) ? stop : first

  return {
    on,
    clear: () => setOn(null),
    /** For the drawing. */
    drawing: {
      onPointerMove: point,
      onPointerDown: point,
      onPointerLeave: () => {
        if (!touched.current) setOn(null)
      },
      // The finger scrolls the page.
      onPointerCancel: () => setOn(null),
      onKeyDown: (e: KeyboardEvent) => {
        const by = { ArrowLeft: [0, -1], ArrowRight: [0, 1], ArrowUp: [-1, 0], ArrowDown: [1, 0] }[e.key]
        if (!by) return
        e.preventDefault()
        const to = { row: tabStop.row + by[0], column: tabStop.column + by[1] }
        if (there(to)) svg.current?.querySelector<SVGElement>(`[data-cell="${to.row}:${to.column}"]`)?.focus()
      },
    },
    /** For one cell of it. */
    cell: (cell: Cell) => ({
      'data-cell': `${cell.row}:${cell.column}`,
      tabIndex: same(cell, tabStop) ? 0 : -1,
      onFocus: () => {
        setStop(cell)
        setOn(cell)
      },
      onBlur: () => setOn(null),
    }),
  }
}
