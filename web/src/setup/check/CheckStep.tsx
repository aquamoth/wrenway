// The check page: is there internet? It follows the one WAN live. The appliance picks the WAN port
// by itself, so the owner is never asked which port to use; the row names it, and opens a bottom
// sheet with its address and upstream gateway. Grown from the check page on
// prototype/first-boot-journey; the firmware row and "Change" on the WAN row are later slices.
//
// The prototype's drawing of the box's ports waits for the HAL to report which ports the box has
// and which one this device is on.
import { useCallback, useEffect, useState } from 'react'
import { useLive } from '../../api/live'
import { cx } from '../../ui/cx'
import { internetState } from './internet'
import { WanSheet } from './WanSheet'

export function CheckStep() {
  const wan = useLive('wans')?.[0]
  const [open, setOpen] = useState(false)
  const close = useCallback(() => setOpen(false), [])
  // A WAN with a lease has details to show; without one, there is nothing to open.
  const hasDetails = !!wan?.status.lease
  useEffect(() => {
    if (!hasDetails) setOpen(false)
  }, [hasDetails])

  // Nothing until the appliance has said what it sees, so the page never claims "no cable" early.
  if (!wan) return null
  const state = internetState(wan)
  const row = 'flex min-h-14 w-full items-center gap-3 py-2 text-left'
  const content = (
    <>
      <span className="w-8 text-center text-2xl" aria-hidden="true">🌐</span>
      <span className="min-w-0 flex-1">
        <span className="block font-medium">Internet</span>
        <span className={cx('block text-sm', state.ok ? 'text-emerald-700' : 'text-amber-700')}>{state.text}</span>
      </span>
    </>
  )

  return (
    <div className="py-3">
      {hasDetails ? (
        <button type="button" onClick={() => setOpen(true)} className={cx(row, 'active:bg-slate-50')}>
          {content}
          <span className="text-xl text-slate-300" aria-hidden="true">›</span>
        </button>
      ) : (
        <div className={row}>{content}</div>
      )}
      {!state.ok && (
        <div className="mt-3 rounded-2xl bg-blue-50 p-4 text-center font-semibold text-blue-900">
          {wan.status.lease ? 'The internet cable is in, but no internet comes through' : 'Plug the internet cable into a free port'}
        </div>
      )}
      <WanSheet wan={wan} open={open} onClose={close} />
    </div>
  )
}
