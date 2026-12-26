// The browser's Back and Forward (#476): a mouse's back button, a phone's back gesture. Each page
// shown is an entry in the browser's history, and so is each bottom sheet and confirmation dialog
// over it, so Back dismisses the top one first, and only then goes to the page before.
//
// An entry a sheet made names it. Once that sheet is gone, however it was dismissed, its entry is
// stale, and the page steps back off it wherever it finds itself on one: as the sheet goes, on a
// Forward to it, and after a reload.
import { useEffect, useRef } from 'react'

/** A sheet or a dialog that is open, by the name its entry has, and whether it has that entry yet. */
type Over = { key: string; close: () => void; entered: boolean }

/** Those open, the top one last. */
const open: Over[] = []
let made = 0

/** Whether the page is on its way off a stale entry: the browser goes back in its own time. */
let leaving = false
/** What adds an entry meanwhile, and so waits: the step back would take the new entry with it. */
let waiting: (() => void)[] = []

const overInEntry = () => (history.state as { over?: string } | null)?.over

/** Steps back off a stale entry; on any other, does what waited for that. */
function settle() {
  const key = overInEntry()
  if (key !== undefined && !open.some((o) => o.key === key)) {
    if (!leaving) history.back()
    leaving = true
    return
  }
  const ready = waiting
  waiting = []
  ready.forEach((add) => add())
}

function whenSettled(add: () => void) {
  waiting.push(add)
  settle()
}

const enter = (over: Over) =>
  whenSettled(() => {
    if (!open.includes(over)) return
    over.entered = true
    history.pushState({ over: over.key }, '')
  })

function onPopState() {
  leaving = false
  const key = overInEntry()
  const at = open.findIndex((o) => o.key === key)
  if (key === undefined || at >= 0) {
    // One that still waits for its entry was opened since, over the page this came back to: it stays.
    const above = open.slice(at + 1).filter((o) => o.entered).reverse()
    above.forEach((o) => {
      o.entered = false
      o.close()
    })
    // One that can't be dismissed now, such as Restart's while the router restarts, gets its entry back.
    setTimeout(() => open.filter((o) => above.includes(o)).forEach(enter))
  }
  settle()
}

/** Follows the browser's Back and Forward from here on: once, as the page loads. */
export function followBack() {
  window.addEventListener('popstate', onPopState)
  settle()
}

/** Shows another page, at `address`, with `show`: Back returns to the one shown now. */
export function visit(address: string, show: () => void) {
  whenSettled(() => {
    history.pushState(null, '', address)
    show()
  })
}

/** While `isOpen`, the browser's Back does `onClose`, for the top sheet or dialog alone. */
export function useBackCloses(isOpen: boolean, onClose: () => void) {
  // The latest one, so that drawing the page again adds no entry.
  const latest = useRef(onClose)
  useEffect(() => {
    latest.current = onClose
  })
  useEffect(() => {
    if (!isOpen) return
    // Named by the page load too: an entry from before a reload is never taken for a new sheet's.
    const over = { key: `${performance.timeOrigin}-${made++}`, close: () => latest.current(), entered: false }
    open.push(over)
    enter(over)
    return () => {
      open.splice(open.indexOf(over), 1)
      settle()
    }
  }, [isOpen])
}
