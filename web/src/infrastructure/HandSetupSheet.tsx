// A switch's or access point's hand-setup steps (#151, #158): what the router's plan has it set to,
// which the owner sets by hand on its own settings page. First its address, left on DHCP (the router
// hands it one and follows it, since its lease moves it: `record_lease`) or fixed, and SNMP, which the
// router's check reads it by; then its ports by role (`status.hand_setup`, worked out from its links:
// ports with a link are trunks, the LAN untagged and every group VLAN tagged; ports with an inferred
// switch behind stay on the LAN untagged; every other port gets MAC authentication (MAB) against the
// router, and an access point's Wi-Fi a VLAN per client from RADIUS), or the rule they follow while
// they aren't known, before it is trusted; then the router as the RADIUS server, with the secret to
// copy, and RADIUS Disconnect turned on.
//
// An item not trusted yet lists them in its own sheet, above Check its settings and Trust
// (HandSetupSteps); a trusted one has a row that opens them in a sheet of their own over its sheet
// (HandSetupSheet). Both read the item live by id, so the steps follow the links.
import { useEffect, useState } from 'react'
import type { Infrastructure } from '../api/client'
import { useLive } from '../api/live'
import { BottomSheet } from '../ui/BottomSheet'
import { cx } from '../ui/cx'
import type { SheetProps } from '../ui/sheets'
import { portSteps } from './handSetup'

export function HandSetupSheet({ id, open, onClose }: SheetProps & { id: string }) {
  const item = useLive('infrastructure')?.find((i) => i.id === id)
  if (!item?.status.hand_setup) return null
  return (
    <BottomSheet open={open} onClose={onClose} label="Hand-setup steps">
      <h2 className="text-xl font-bold">Hand-setup steps</h2>
      <p className="mt-1 text-slate-600">Set these on {item.spec.name}'s own settings page.</p>
      <div className="mt-4 rounded-2xl bg-white p-4 shadow-sm">
        <HandSetupSteps item={item} />
      </div>
    </BottomSheet>
  )
}

/** Every hand-setup step of `item`, numbered. */
export function HandSetupSteps({ item, className }: { item: Infrastructure; className?: string }) {
  const setup = item.status.hand_setup
  return (
    <ol aria-label="Hand-setup steps" className={cx('list-decimal space-y-3 pl-5 marker:text-slate-400', className)}>
      <li>Leave it on DHCP: the router hands it an address and keeps track of it. A fixed address works too.</li>
      <li>
        Turn on SNMP v2c, read-only, with the community <code className="font-mono">public</code>.
      </li>
      {portSteps(item).map((step) => (
        <li key={step}>{step}</li>
      ))}
      {setup && (
        <>
          <li>
            RADIUS server: {setup.radius_server ?? 'the router'}, port {setup.radius_port}, with this secret:
            {setup.radius_secret && <Secret secret={setup.radius_secret} />}
          </li>
          <li>RADIUS Disconnect (dynamic authorization) on, from the router, port {setup.disconnect_port}.</li>
        </>
      )}
    </ol>
  )
}

/** The RADIUS secret, shown as it is, since it is typed into the switch, with Copy where the browser can. */
function Secret({ secret }: { secret: string }) {
  const [copied, setCopied] = useState(false)
  useEffect(() => setCopied(false), [secret])
  const copy = () => navigator.clipboard.writeText(secret).then(() => setCopied(true), () => setCopied(false))
  return (
    <span className="mt-1 flex items-center justify-between gap-3">
      <code className="font-mono break-all select-all">{secret}</code>
      {navigator.clipboard && (
        <button type="button" onClick={() => void copy()} className="min-h-10 shrink-0 rounded-lg px-2 text-sm font-semibold text-blue-600 active:bg-blue-50">
          {copied ? 'Copied' : 'Copy'}
        </button>
      )}
    </span>
  )
}
