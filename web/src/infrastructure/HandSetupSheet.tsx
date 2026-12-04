// A reported switch's or access point's hand-setup steps (#151), in a sheet of their own over its
// sheet: what the router's plan has it set to, which the owner sets by hand on its own settings page,
// worked out from its links (`status.hand_setup`). Ports with a link are trunks (the LAN untagged,
// every group VLAN tagged); ports with an inferred switch behind stay on the LAN untagged; every other
// port gets MAC authentication (MAB) against the router, and an access point's Wi-Fi a VLAN per client
// from RADIUS; then the router as the RADIUS server, with the secret to copy, and RADIUS Disconnect
// turned on. The sheet reads the item live by id, so the steps follow the links.
import { useEffect, useState } from 'react'
import { useLive } from '../api/live'
import { BottomSheet } from '../ui/BottomSheet'
import type { SheetProps } from '../ui/sheets'
import { portSteps } from './handSetup'

export function HandSetupSheet({ id, open, onClose }: SheetProps & { id: string }) {
  const item = useLive('infrastructure')?.find((i) => i.id === id)
  const setup = item?.status.hand_setup
  if (!item || !setup) return null
  return (
    <BottomSheet open={open} onClose={onClose} label="Hand-setup steps">
      <h2 className="text-xl font-bold">Hand-setup steps</h2>
      <p className="mt-1 text-slate-600">Set these on {item.spec.name}'s own settings page.</p>
      <ol className="mt-4 list-decimal space-y-3 rounded-2xl bg-white py-4 pr-4 pl-9 shadow-sm marker:text-slate-400">
        {portSteps(item).map((step) => (
          <li key={step}>{step}</li>
        ))}
        <li>
          RADIUS server: {setup.radius_server ?? 'the router'}, port {setup.radius_port}, with this secret:
          {setup.radius_secret && <Secret secret={setup.radius_secret} />}
        </li>
        <li>RADIUS Disconnect (dynamic authorization) on, from the router, port {setup.disconnect_port}.</li>
      </ol>
    </BottomSheet>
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
