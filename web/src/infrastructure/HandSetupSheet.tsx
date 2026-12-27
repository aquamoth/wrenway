// A switch's or access point's hand-setup steps (#151, #158): what the router's plan has it set to,
// which the owner sets by hand on its own settings page. First SNMP, which the router reads it by
// once it is trusted: v2c, read-only, with the router's own community (#194), picked once as the
// RADIUS secret is, with the copy icon too, and public turned off; then its ports by role (`status.hand_setup`, worked out from its links: ports with a link are
// trunks, the LAN untagged and every group VLAN and the Infrastructure VLAN tagged; ports with an
// inferred switch behind stay on the LAN untagged; every other port gets MAC
// authentication (MAB) against the router, and an access point's Wi-Fi a VLAN per client from
// RADIUS), or the rule they follow while they aren't known, before it is trusted; then the router as the RADIUS server, with the secret to
// copy (the copy icon, as the Wi-Fi password has), and RADIUS Disconnect turned on; last its
// management address, on the Infrastructure network's VLAN (#179), left on DHCP, recommended (the
// router hands it one and follows it, since its lease moves it: `record_lease`), or fixed. Last, since
// it moves it off the LAN once its way up carries that VLAN.
//
// One reached by cable during setup is trusted from the moment it is found and has these steps at once
// (#203); one found from Activate on (#487) or reached over Wi-Fi gets them once the owner trusts it
// (#170). They are in a sheet of their own, over
// the item's (#364), with Open settings and Check settings at its foot (CheckSettings.tsx): the check
// confirms them, and what isn't set as they say shows above them too, as the item's anomalies. It reads
// the item live by id, so the steps follow the links.
import type { Infrastructure } from '../api/client'
import { useLive } from '../api/live'
import { BottomSheet } from '../ui/BottomSheet'
import { Address, CopyButton } from '../ui/CopyButton'
import type { SheetProps } from '../ui/sheets'
import { CheckSettings, OpenSettings } from './CheckSettings'
import { addressStep, noMacAuthentication, portSteps } from './handSetup'
import { isNotSetUp, ItemAnomalies } from './ItemAnomalies'

export function HandSetupSheet({ id, open, onClose }: SheetProps & { id: string }) {
  const item = useLive('infrastructure')?.find((i) => i.id === id)
  if (!item) return null
  return (
    <BottomSheet
      open={open}
      onClose={onClose}
      label="Hand-setup steps"
      bar={
        <div className="grid grid-cols-2 gap-3">
          <OpenSettings item={item} />
          <CheckSettings item={item} />
        </div>
      }
    >
      <h2 className="text-xl font-bold">Hand-setup steps</h2>
      <p className="mt-1 text-slate-600">Set these on {item.spec.name}'s own settings page.</p>
      <ItemAnomalies item={item} show={isNotSetUp} />
      <div className="mt-4 rounded-2xl bg-white p-4 shadow-sm">
        <HandSetupSteps item={item} />
      </div>
    </BottomSheet>
  )
}

/**
 * Every hand-setup step of `item`, numbered. A model known to lack MAC authentication has no RADIUS
 * steps, and a line under the steps says why (#193); for any other they hold only if it supports MAB.
 */
function HandSetupSteps({ item, className }: { item: Infrastructure; className?: string }) {
  const setup = item.status.hand_setup
  const why = noMacAuthentication(item)
  const ifMab = setup?.mac_authentication === 'unknown' ? 'If it supports MAB, ' : ''
  return (
    <div className={className}>
      <ol aria-label="Hand-setup steps" className="list-decimal space-y-3 pl-5 marker:text-slate-400">
        <li>
          {setup?.snmp_community ? (
            <>
              Turn off the SNMP community public. Turn on SNMP v2c, read-only, with this community:
              <Secret secret={setup.snmp_community} label="Copy community" />
            </>
          ) : (
            'Turn off the SNMP community public. Turn on SNMP v2c, read-only.'
          )}
        </li>
        {portSteps(item).map((step) => (
          <li key={step}>{step}</li>
        ))}
        {setup && !why && (
          <>
            <li>
              {ifMab ? `${ifMab}the RADIUS server` : 'RADIUS server'}: {setup.radius_server ? <Address address={setup.radius_server} /> : 'the router'}, port {setup.radius_port}, with this secret:
              {setup.radius_secret && <Secret secret={setup.radius_secret} label="Copy secret" />}
            </li>
            <li>
              {ifMab ? `${ifMab}RADIUS Disconnect` : 'RADIUS Disconnect'} (dynamic authorization) on, from the router, port {setup.disconnect_port}.
            </li>
          </>
        )}
        <li>{withAddress(addressStep(item), setup?.infrastructure_subnet, 'Copy subnet')}</li>
      </ol>
      {why && <p className="mt-3 text-sm text-slate-600">{why}</p>}
    </div>
  )
}

/** `text` with the address or subnet `value` in it, if it is, followed by its copy icon. */
function withAddress(text: string, value: string | null | undefined, label: string) {
  const at = value ? text.indexOf(value) : -1
  if (!value || at < 0) return text
  return (
    <>
      {text.slice(0, at)}
      <Address address={value} label={label} />
      {text.slice(at + value.length)}
    </>
  )
}

/** The RADIUS secret or the SNMP community, shown as it is, since it is typed into the switch, with the copy icon where the browser can copy. */
function Secret({ secret, label }: { secret: string; label: string }) {
  return (
    <span className="mt-1 flex items-center justify-between gap-3">
      <code className="font-mono break-all select-all">{secret}</code>
      <CopyButton text={secret} label={label} />
    </span>
  )
}
