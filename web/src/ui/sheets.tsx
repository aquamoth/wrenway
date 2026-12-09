// The bottom sheets of a page, the wizard's steps and the daily view alike: each holds them in a
// `SheetHost` (setup/Wizard.tsx, daily/Daily.tsx), so they go with the page that opened them. Any part
// of the page opens one with `useOpenSheet()`, handing over how to draw it:
// `openSheet((sheet) => <DeviceSheet id={id} {...sheet} />)`. Sheets stack, so a device opened from its
// group's sheet slides up over it, and dismissing it shows the group again.
//
// A sheet is drawn by a component that takes `SheetProps` and puts a <BottomSheet> around its content.
// It reads its item live by id, so it always shows the item as the appliance has it now.
import { createContext, Fragment, useCallback, useContext, useRef, useState, type ReactNode } from 'react'
import { SLIDE_AWAY } from '../ui/BottomSheet'

/** What every sheet gets: whether it is open, and how it is dismissed. */
export type SheetProps = { open: boolean; onClose: () => void }

type Draw = (sheet: SheetProps) => ReactNode

// Outside a SheetHost nothing could draw the sheet, so opening one there is a mistake in the code, and
// says so rather than doing nothing.
const OpenSheet = createContext<(draw: Draw) => void>(() => {
  throw new Error('A sheet was opened outside a SheetHost: the daily view and every step of the wizard hold one.')
})

/** Opens a sheet over everything on screen, the sheets already open included. */
export const useOpenSheet = () => useContext(OpenSheet)

/** Holds the open sheets, and lets everything inside it open more. */
export function SheetHost({ children }: { children: ReactNode }) {
  const [sheets, setSheets] = useState<{ key: number; draw: Draw; open: boolean }[]>([])
  const next = useRef(0)

  const open = useCallback((draw: Draw) => {
    const key = next.current++
    setSheets((sheets) => [...sheets, { key, draw, open: true }])
  }, [])

  // A dismissed sheet slides away first, and only then leaves the stack.
  const close = useCallback((key: number) => {
    setSheets((sheets) => sheets.map((s) => (s.key === key ? { ...s, open: false } : s)))
    setTimeout(() => setSheets((sheets) => sheets.filter((s) => s.key !== key)), SLIDE_AWAY)
  }, [])

  return (
    <OpenSheet.Provider value={open}>
      {children}
      {sheets.map((s) => (
        <Fragment key={s.key}>{s.draw({ open: s.open, onClose: () => close(s.key) })}</Fragment>
      ))}
    </OpenSheet.Provider>
  )
}
