// What a step of the wizard gets from it, and how it puts its buttons in the wizard's action bar.
import { createContext, useContext } from 'react'
import { createPortal } from 'react-dom'
import type { Setup } from '../api/client'
import { ActionBar, type Action } from '../ui/ActionBar'

export type StepProps = {
  setup: Setup
  /** Moves the wizard on to the next step; resolves `false` when the appliance refused. */
  next: () => Promise<boolean>
  /** Asks the appliance where setup is again, and shows that: once it is activated, the daily view. */
  refresh: () => Promise<void>
}

/** Where a step's action bar goes: outside the sliding page, so it stays put between steps. */
export const ActionSlot = createContext<HTMLElement | null>(null)

/** A step's buttons, in the wizard's action bar at the bottom of the screen. */
export function StepActions({ actions }: { actions: Action[] }) {
  const slot = useContext(ActionSlot)
  return slot ? createPortal(<ActionBar actions={actions} />, slot) : null
}
