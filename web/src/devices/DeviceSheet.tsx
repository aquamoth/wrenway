// One device in a bottom sheet, grown from the device page of prototype/daily-phone-ui (variant A):
// its head (its icon, which opens the icon picker, and its name as an inline field), its own pause button, the access group it is in, as
// one choice per group, which moves it at once (promoting it, out of Untrusted), a word on what that
// group means for it where that matters, an anomaly on its own cable (a slow one, which clears once fixed), a
// warning when it didn't take its new address after a move (#197, ./moving.ts), a row with its traffic
// now, which opens its traffic (#386), one with its sites while its group counts them (#390), and what the appliance
// knows about it, where "Right now" says it is moving to its group while it is, and its address is
// marked old. Before Activate, one that hands out addresses on the LAN says to turn that off, under
// its head (#318), and one still on an old IP says to reconnect it, there too, before Activate
// and after (#321). The address reserved for it is a field of its own under them (#496, ./ReservedAddress.tsx). Each part is a component of its own, in the order the sheet
// shows them; a control for the device goes in under the head. With several hardware addresses, they
// are listed, each but the first with Not this machine, which splits it off as a device of its own
// (#287, ./HardwareAddresses.tsx). In its action bar, Same machine as…, which opens a sheet of the
// other devices to make one machine with (#287, ./SameMachine.tsx), and Forget this device,
// which asks in a confirmation dialog before it forgets the device (#163, #178, ./ForgetDialog.tsx):
// the sheet goes, and so does the device, from every list; History's Roll back brings it back. On the
// device this page is on, the lockout rules rule it out.
//
// On first boot's Devices step (`firstBoot`, grown from the device sheet on
// prototype/first-boot-journey) nothing is routed until Activate, so the sheet only renames the device
// and places it in a group, with Done to dismiss it.
import { useState, type ReactNode } from 'react'
import { api, MAX_NAME, type Device, type Infrastructure, type Schemas } from '../api/client'
import { useLive } from '../api/live'
import { IN_PLACE, write } from '../api/write'
import type { SheetProps } from '../ui/sheets'
import type { Action } from '../ui/ActionBar'
import { useGroups } from '../groups/live'
import { lookOf } from '../groups/look'
import { BottomSheet } from '../ui/BottomSheet'
import { cx } from '../ui/cx'
import { InlineField } from '../ui/InlineField'
import { Section } from '../ui/Section'
import { DevicePause } from './DevicePause'
import { defaultDeviceIcon, LIKELY_DEVICE_ICONS } from './icon'
import { DeviceIcon } from './DeviceIcon'
import { IconButton } from '../icons/IconButton'
import { GroupChooser } from './GroupChooser'
import { ForgetDialog } from './ForgetDialog'
import { HardwareAddresses } from './HardwareAddresses'
import { DeviceReservedAddress } from './ReservedAddress'
import { SameMachineSheet } from './SameMachine'
import { useOpenSheet } from '../ui/sheets'
import { dbmText } from './signal'
import { movingLine, overdueWarning } from './moving'
import { OLD_IP } from './oldIp'
import { useGroup } from '../groups/live'
import { DeviceAnomalies } from '../infrastructure/ItemAnomalies'
import type { Follow } from '../infrastructure/follow'
import { FollowLink } from '../infrastructure/FollowLink'
import { Address } from '../ui/CopyButton'
import { DeviceSites } from '../sites/SitesRow'
import { TrafficRow } from '../traffic/TrafficRow'

export function DeviceSheet({ id, firstBoot = false, follow, open, onClose }: SheetProps & { id: string; firstBoot?: boolean; follow?: Follow }) {
  const device = useLive('devices')?.find((d) => d.id === id)
  const [forgetting, setForgetting] = useState(false)
  const openSheet = useOpenSheet()
  if (!device) return null
  if (firstBoot) {
    return (
      <BottomSheet open={open} onClose={onClose} label={device.spec.name} actions={[{ label: 'Done', primary: true, leaves: true }]}>
        <DeviceHead device={device} firstBoot />
        <ServerNotice device={device} />
        <OldIpNotice device={device} />
        <GroupChooser device={device} />
      </BottomSheet>
    )
  }
  // A device in the Black hole reaches nothing, for good: a pause would change nothing, so it shows
  // no pause button.
  const offNetwork = device.spec.group === 'black_hole'
  // The router keeps the device it knew first: merged from the other's sheet, this one goes, and the
  // machine's sheet takes its place.
  const merged = (machine: string) => {
    if (machine === id) return
    onClose()
    openSheet((sheet) => <DeviceSheet id={machine} follow={follow} {...sheet} />)
  }
  const actions: Action[] = [
    { label: 'Same machine as…', local: true, onClick: () => openSheet((sheet) => <SameMachineSheet id={id} onMerged={merged} {...sheet} />) },
    { label: 'Forget this device', local: true, ruledOut: device.status.lockout?.forget ?? undefined, onClick: () => setForgetting(true) },
  ]
  return (
    <BottomSheet open={open} onClose={onClose} label={device.spec.name} actions={actions}>
      <DeviceHead device={device} />
      <ServerNotice device={device} />
      <OldIpNotice device={device} />
      {!offNetwork && (
        <div className="mt-4">
          <DevicePause device={device} />
        </div>
      )}
      <GroupChooser device={device} />
      <DeviceNotice group={device.spec.group} />
      <DeviceAnomalies device={device} />
      <DeviceOverdue device={device} />
      <TrafficRow of={{ kind: 'device', id }} />
      <DeviceSites device={device} />
      <DeviceDetails device={device} follow={follow} />
      <DeviceReservedAddress device={device} />
      <HardwareAddresses device={device} />
      <ForgetDialog id={id} name={device.spec.name} open={open && forgetting} onCancel={() => setForgetting(false)} onCloseSheet={onClose} />
    </BottomSheet>
  )
}

/** Before Activate, while the device hands out addresses on the LAN, what to do about it (#318). */
function ServerNotice({ device }: { device: Device }) {
  if (!device.status.dhcp_server) return null
  return <p className="mt-4 rounded-2xl bg-amber-50 p-4 text-amber-900">Turn off its DHCP server.</p>
}

/** While the device is still on an old IP, what to do about it (#321). */
function OldIpNotice({ device }: { device: Device }) {
  if (!device.status.old_ip) return null
  return <p className="mt-4 rounded-2xl bg-orange-50 p-4 text-orange-900">{OLD_IP}</p>
}

/** The device's icon, which opens the icon picker (not on first boot's Devices step), and its name, renamed in place. */
function DeviceHead({ device, firstBoot = false }: { device: Device; firstBoot?: boolean }) {
  const rename = async (name: string) => !(await write(api.PATCH('/api/v1/devices/{id}', { params: { path: { id: device.id } }, body: { spec: { name } } }), IN_PLACE)).refusal
  const saveIcon = async (icon: string | null) => !(await write(api.PATCH('/api/v1/devices/{id}', { params: { path: { id: device.id } }, body: { spec: { icon } } }))).refusal
  return (
    <div className="flex items-center gap-3">
      {firstBoot ? (
        <span className="flex size-14 shrink-0 items-center justify-center text-slate-700" aria-hidden="true">
          <DeviceIcon icon={device.spec.icon} likely={device.status} size={34} />
        </span>
      ) : (
        <IconButton current={device.spec.icon} fallback={defaultDeviceIcon(device.status)} likely={LIKELY_DEVICE_ICONS} save={saveIcon} />
      )}
      <InlineField label="Name" value={device.spec.name} save={rename} maxLength={MAX_NAME} className="min-w-0 flex-1" />
    </div>
  )
}

/** What being in its access group means for the device, where the web UI has words for it (Untrusted, the Black hole). */
function DeviceNotice({ group }: { group: string }) {
  const { forDevice } = lookOf(group)
  if (!forDevice) return null
  return <p className={cx('mt-4 rounded-2xl p-4 text-sm', forDevice.note)}>{forDevice.text}</p>
}

/** What the appliance knows about the device: where it joins the network (its attachment point, "Connected to", whose item follows the cable there on the Network tab; each place, with its separation, when it is in several at once, #256), its Wi-Fi signal where its access point tells, and how strongly it is kept apart (its separation: the weakest of its places). */
function DeviceDetails({ device, follow }: { device: Device; follow?: Follow }) {
  const infrastructure = useLive('infrastructure')
  const signal = device.status.attachment_points.find((p) => p.signal_dbm != null)?.signal_dbm ?? device.status.signal_dbm
  const { moving, ip_address } = device.status
  const groups = useGroups()
  const group = groups?.find((g) => g.id === device.spec.group)?.spec.name ?? device.spec.group
  const from = groups?.find((g) => g.id === moving?.from_group)?.spec.name
  const old = from ? `(old · ${from})` : '(old)'
  const rows: [string, ReactNode][] = [
    ['Right now', moving ? movingLine(moving, group) : device.status.online ? 'Online' : 'Offline'],
    ['Connected to', connectedTo(device, infrastructure ?? [], follow)],
    ...(signal != null ? [['Signal', dbmText(signal)] as [string, ReactNode]] : []),
    ['Separation', SEPARATION[device.status.separation ?? 'unknown']],
    ['Address', ip_address ? <Address address={ip_address}>{moving ? <span className="whitespace-normal wrap-anywhere">{ip_address} {old}</span> : ip_address}</Address> : '—'],
    // Several are listed on their own (./HardwareAddresses.tsx).
    ...(device.status.hardware_addresses.length < 2 ? [['Hardware address', device.status.hardware_addresses[0] ?? '—'] as [string, ReactNode]] : []),
  ]
  return (
    <Section title="Details">
      <div className="divide-y divide-slate-100 rounded-2xl bg-white px-4 py-1 text-sm shadow-sm">
        {rows.map(([k, v]) => (
          <div key={k} className="flex justify-between gap-4 py-2">
            <span className="text-slate-500">{k}</span>
            <span className="truncate font-medium">{v}</span>
          </div>
        ))}
      </div>
    </Section>
  )
}

/** The warning once the device is past the time it had to take its new address in its group's subnet, and still holds its old one. */
function DeviceOverdue({ device }: { device: Device }) {
  const group = useGroup(device.spec.group)?.spec.name ?? device.spec.group
  if (!device.status.moving?.overdue) return null
  const { why, fix } = overdueWarning(group)
  return (
    <div role="alert" className="mt-4 rounded-2xl border border-orange-300 bg-orange-50 p-4">
      <p className="font-medium text-orange-950">{why}</p>
      <p className="mt-1 text-sm text-orange-900">{fix}</p>
    </div>
  )
}

const SEPARATION = { strong: 'Strong', weak: 'Weak', unknown: '—' }

/** Where the device joins the network: its attachment point; in several places at once (#256), each on a line of its own with its separation there. */
function connectedTo(device: Device, infrastructure: Infrastructure[], follow?: Follow): ReactNode {
  const places = device.status.attachment_points
  if (places.length < 2) return attachment(device.status.attachment_point, infrastructure, places[0]?.unknown, follow)
  return places.map(({ at, separation, unknown }) => (
    <span key={`${at.item}:${at.port ?? ''}`} className="block truncate">
      {attachment(at, infrastructure, unknown, follow)} · {SEPARATION[separation]}
    </span>
  ))
}

/** One place the device joins the network, in words: an item's port, an access point's Wi-Fi or the router's own, or behind an item whose port can't be told; "Unknown" where the appliance only puts it at an access point since it can't tell where it is (`unknown`), which would read as its Wi-Fi; the item follows the cable to it, arriving on that port. */
function attachment(point: Schemas['ItemPort'] | null | undefined, infrastructure: Infrastructure[], unknown?: boolean, follow?: Follow): ReactNode {
  if (!point) return '—'
  const item = infrastructure.find((i) => i.id === point.item)
  if (unknown && !point.port && item?.spec.kind === 'access_point') return 'Unknown'
  const name = (
    <FollowLink to={{ kind: 'item', id: point.item, port: point.port ?? undefined }} follow={follow}>
      {item?.spec.name ?? point.item}
    </FollowLink>
  )
  if (point.port) return <>{name}, port {point.port}</>
  return item?.spec.kind === 'access_point' || item?.spec.kind === 'appliance' ? <>{name}, Wi-Fi</> : name
}
