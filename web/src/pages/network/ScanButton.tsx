// Scan on the Network tab (#164): the same scan as first boot's (infrastructure/scan.ts), so a switch
// or an access point plugged in after Activate can be found. It is a small text button right of the
// tab's title, which says how far a running scan has come in its own label ("Scanning… 40%"), as
// first boot's does. What a scan finds shows on the scheme, untrusted (scheme.ts), and its sheet sets
// it up, checks it and trusts it. A component of its own, so the scheme's redesign (#161) can move it.
import { scanAction, useScan } from '../../infrastructure/scan'
import { cx } from '../../ui/cx'
import { blocked, useSend } from '../../ui/send'
import { Spinner } from '../../ui/Spinner'

export function ScanButton() {
  const action = scanAction(useScan(), 'Scan')
  const { hint, pending, send } = useSend()
  const onClick = action.onClick
  return (
    <button
      type="button"
      disabled={action.disabled}
      {...blocked(hint)}
      aria-busy={pending === 'scan' || undefined}
      onClick={() => onClick && send('scan', onClick)}
      className={cx('-my-1 min-h-10 rounded-lg px-3 text-sm font-semibold text-blue-600 tabular-nums disabled:text-slate-500', hint ? 'cursor-not-allowed opacity-40' : 'active:bg-blue-50')}
    >
      {action.label}
      {pending === 'scan' && <Spinner className="ml-2" />}
    </button>
  )
}
