// The check page: is there internet? It follows the one WAN live. The appliance picks the WAN port
// by itself, so the owner is never asked which port to use; the row names it, and opens a bottom
// sheet where the owner can make another port the WAN by hand, with the WAN's address and upstream
// gateway. Under it, each other port where another router hands out addresses is named, since
// that router confuses the household's devices. Grown from the check page on
// prototype/first-boot-journey; the firmware row is a later slice.
//
// It is the wizard's first step, before the admin password, so it works with no session. Next
// moves on to the password whatever the check says: a router may run without internet, in a lab
// say, and its button says so when there is none.
import { useCallback, useEffect, useState } from 'react'
import { useLive } from '../../api/live'
import { cx } from '../../ui/cx'
import { StepActions, type StepProps } from '../step'
import { internetState } from './internet'
import { WanSheet } from './WanSheet'

const row = 'flex min-h-14 w-full items-center gap-3 py-2 text-left'

export function CheckStep({ next }: StepProps) {
  const wan = useLive('wans')?.[0]
  const [open, setOpen] = useState(false)
  const close = useCallback(() => setOpen(false), [])
  // While the appliance can't see its ports there is nothing to choose from, so nothing to open.
  const canOpen = !!wan && !wan.status.checking
  useEffect(() => {
    if (!canOpen) setOpen(false)
  }, [canOpen])

  // Nothing until the first answer arrives; until the appliance can see its ports, it says
  // "Checking…", so the page never claims there is no cable when nobody knows.
  if (!wan) return null
  const state = internetState(wan)
  const online = wan.status.checking || (!!wan.status.lease && wan.status.internet)
  const content = <RowContent icon="🌐" name="Internet" status={state.text} color={state.color} />

  return (
    <div className="py-3">
      {canOpen ? (
        <button type="button" onClick={() => setOpen(true)} className={cx(row, 'active:bg-slate-50')}>
          {content}
          <span className="text-xl text-slate-300" aria-hidden="true">›</span>
        </button>
      ) : (
        <div className={row}>{content}</div>
      )}
      {state.hint && <div className="mt-3 rounded-2xl bg-blue-50 p-4 text-center font-semibold text-blue-900">{state.hint}</div>}
      {wan.status.other_routers.length > 0 && (
        <ul className="mt-3">
          {wan.status.other_routers.map((port) => (
            <li key={port} className={row}>
              <RowContent icon="📦" name={`Port ${port}`} status="Another router is handing out addresses on this port" color="text-amber-700" />
            </li>
          ))}
        </ul>
      )}
      <WanSheet wan={wan} open={open} onClose={close} />
      <StepActions actions={[{ label: online ? 'Next' : 'Continue without internet', primary: true, leaves: true, onClick: next }]} />
    </div>
  )
}

/** A row's icon, name and status line, in the colour of its state. */
function RowContent({ icon, name, status, color }: { icon: string; name: string; status: string; color: string }) {
  return (
    <>
      <span className="w-8 text-center text-2xl" aria-hidden="true">{icon}</span>
      <span className="min-w-0 flex-1">
        <span className="block font-medium">{name}</span>
        <span className={cx('block text-sm', color)}>{status}</span>
      </span>
    </>
  )
}
