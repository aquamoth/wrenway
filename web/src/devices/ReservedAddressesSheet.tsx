// Every reserved address (#496), in a bottom sheet the Devices tab opens: a row for each, lowest first,
// with whose it is, which opens it, and "+ Reserve an address", which opens a sheet for a new one. The
// device may be offline, or one the router has never seen: that one is entered by its hardware address,
// with a name and the access group it is in once it turns up. Only the part of the address after its group's
// network is typed.
import { useEffect, useId, useState, type ReactNode } from 'react'
import { api, isUnreachable, MAX_NAME, type Device, type ReservedAddress } from '../api/client'
import { useLive } from '../api/live'
import { IN_PLACE, write } from '../api/write'
import { GroupPill } from '../groups/GroupPill'
import { useGroup, useGroups } from '../groups/live'
import { BottomSheet, dismissThen } from '../ui/BottomSheet'
import { ConfirmDialog } from '../ui/ConfirmDialog'
import { cx } from '../ui/cx'
import { InlineField } from '../ui/InlineField'
import { Section } from '../ui/Section'
import { useOpenSheet, type SheetProps } from '../ui/sheets'
import { DeviceIcon } from './DeviceIcon'
import { choices, networkPart, whole } from './reserved'
import { Elsewhere, onlyNumber, release, ReservedAddressField } from './ReservedAddress'

/** Whose a reserved address is, by name: the device's, or the one given for a device not seen yet. */
const nameOf = (reserved: ReservedAddress, device?: Device) => device?.spec.name ?? reserved.spec.name ?? reserved.id

export function ReservedAddressesSheet({ open, onClose }: SheetProps) {
  const reserved = useLive('reserved_addresses')
  const devices = useLive('devices')
  const openSheet = useOpenSheet()
  const add = (
    <button type="button" onClick={() => openSheet((sheet) => <NewReservedAddressSheet {...sheet} />)} className="text-sm font-semibold text-blue-600">
      + Reserve an address
    </button>
  )
  return (
    <BottomSheet open={open} onClose={onClose} label="Reserved addresses">
      <Section title="Reserved addresses" action={add}>
        {reserved?.length === 0 && <p className="px-1 text-sm text-slate-500">None yet.</p>}
        {!!reserved?.length && (
          <ul className="divide-y divide-slate-100 rounded-2xl bg-white px-3 py-1 shadow-sm">
            {reserved.map((r) => <ReservedRow key={r.id} reserved={r} device={devices?.find((d) => d.id === r.status.device)} />)}
          </ul>
        )}
      </Section>
    </BottomSheet>
  )
}

function ReservedRow({ reserved, device }: { reserved: ReservedAddress; device?: Device }) {
  const openSheet = useOpenSheet()
  const elsewhere = useGroup(device?.spec.group ?? '')?.spec.name
  const waits = !reserved.status.in_use && elsewhere
  return (
    <li>
      <button type="button" onClick={() => openSheet((sheet) => <ReservedAddressSheet id={reserved.id} {...sheet} />)} className="flex min-h-14 w-full items-center gap-3 py-2 text-left active:bg-slate-50">
        <span className="flex w-8 justify-center text-2xl text-slate-600" aria-hidden="true">
          <DeviceIcon icon={device?.spec.icon} os={device?.status.likely_os} />
        </span>
        <span className="min-w-0 flex-1">
          <span className="block truncate font-medium">{nameOf(reserved, device)}</span>
          <span className={cx('block truncate text-xs tabular-nums', waits ? 'text-amber-700' : 'text-slate-500')}>
            {reserved.spec.ip_address}
            {waits ? ` · Now in ${elsewhere}` : !reserved.status.device && ' · Not seen yet'}
          </span>
        </span>
        {reserved.status.group && <GroupPill id={reserved.status.group} />}
        <span className="text-xl text-slate-300" aria-hidden="true">›</span>
      </button>
    </li>
  )
}

/** One reserved address: whose it is, the address, changed in place while its device is in the group it is for, and Remove, which asks first. */
export function ReservedAddressSheet({ id, open, onClose }: SheetProps & { id: string }) {
  const reserved = useLive('reserved_addresses')?.find((r) => r.id === id)
  const device = useLive('devices')?.find((d) => d.id === reserved?.status.device)
  const subnet = useGroup(reserved?.status.group ?? '')?.spec.subnet
  const [removing, setRemoving] = useState(false)
  if (!reserved) return null
  const name = nameOf(reserved, device)
  const { ip_address } = reserved.spec
  const rename = async (name: string) =>
    !(await write(api.PUT('/api/v1/reserved-addresses/{id}', { params: { path: { id } }, body: { spec: { ip_address, name } } }), IN_PLACE)).refusal
  return (
    <BottomSheet open={open} onClose={onClose} label={name} actions={[{ label: 'Remove', local: true, onClick: () => setRemoving(true) }]}>
      {reserved.status.device ? (
        <h2 className="truncate px-1 text-xl font-semibold">{name}</h2>
      ) : (
        <InlineField label="Name" value={reserved.spec.name ?? ''} save={rename} maxLength={MAX_NAME} placeholder="Name" />
      )}
      <Section title="Reserved address">
        {reserved.status.in_use && subnet ? <ReservedAddressField id={id} label="Reserved address" subnet={subnet} ip={ip_address} optional={false} /> : <Elsewhere reserved={reserved} />}
      </Section>
      <Section title="Details">
        <div className="divide-y divide-slate-100 rounded-2xl bg-white px-4 py-1 text-sm shadow-sm">
          <Detail name="Right now">{!device ? 'Not seen yet' : device.status.online ? 'Online' : 'Offline'}</Detail>
          <Detail name="Hardware address">{id}</Detail>
          {reserved.status.group && <Detail name="Access group"><GroupPill id={reserved.status.group} /></Detail>}
        </div>
      </Section>
      <ConfirmDialog open={open && removing} title={`Remove ${ip_address}?`} action="Remove" onConfirm={() => dismissThen(onClose, () => release(id))} onCancel={() => setRemoving(false)}>
        <p>{name} no longer has an address of its own.</p>
      </ConfirmDialog>
    </BottomSheet>
  )
}

function Detail({ name, children }: { name: string; children: ReactNode }) {
  return (
    <div className="flex items-center justify-between gap-4 py-2">
      <span className="text-slate-500">{name}</span>
      <span className="truncate font-medium">{children}</span>
    </div>
  )
}

/** The choice for a device the router has never seen. */
const NOT_SEEN = 'not-seen'

export function NewReservedAddressSheet({ open, onClose }: SheetProps) {
  const devices = useLive('devices')
  const reserved = useLive('reserved_addresses')
  const offered = choices(devices ?? [], reserved ?? [])
  const [chosen, setChosen] = useState('')
  const groups = useGroups()
  const [hardwareAddress, setHardwareAddress] = useState('')
  const [pickedGroup, setPickedGroup] = useState('')
  const [name, setName] = useState('')
  const [address, setAddress] = useState('')
  const [refused, setRefused] = useState<string | null>(null)
  // Anything new makes the last refusal old news.
  useEffect(() => setRefused(null), [chosen, hardwareAddress, pickedGroup, name, address])

  const unseen = chosen === NOT_SEEN
  const id = unseen ? hardwareAddress.trim() : chosen
  const group = unseen ? pickedGroup : offered.find((c) => c.hardware_address === chosen)?.device.spec.group
  const subnet = groups?.find((g) => g.id === group)?.spec.subnet
  const needs = !chosen ? 'a device' : !id ? 'a hardware address' : !subnet ? 'an access group' : !address.trim() ? 'an address' : null
  const make = async () => {
    if (!subnet) return
    const spec = { ip_address: whole(address.trim(), subnet), ...(unseen && name.trim() ? { name: name.trim() } : {}) }
    const { refusal } = await write(api.PUT('/api/v1/reserved-addresses/{id}', { params: { path: { id } }, body: { spec } }), IN_PLACE)
    if (!refusal) onClose()
    else if (!isUnreachable(refusal)) setRefused(refusal.message)
  }
  const label = needs ? `Reserve · needs ${needs}` : refused ? `Reserve · ${refused}` : 'Reserve'
  const network = subnet && networkPart(subnet)
  return (
    <BottomSheet open={open} onClose={onClose} label="Reserve an address" actions={[{ label, primary: true, disabled: !!needs, onClick: make }]}>
      <h2 className="px-1 text-xl font-semibold">Reserve an address</h2>
      <Section title="Device">
        <Select label="Device" value={chosen} onChange={setChosen}>
          <option value="" disabled>Choose a device</option>
          <option value={NOT_SEEN}>One not seen yet</option>
          {offered.map((c) => <option key={c.hardware_address} value={c.hardware_address}>{c.label}</option>)}
        </Select>
      </Section>
      {unseen && (
        <>
          <Section title="Hardware address">
            <Field label="Hardware address" value={hardwareAddress} onChange={setHardwareAddress} placeholder="02:00:00:00:00:01" />
          </Section>
          <Section title="Name">
            <Field label="Name" value={name} onChange={setName} placeholder="Optional" maxLength={MAX_NAME} />
          </Section>
          <Section title="Access group">
            <Select label="Access group" value={pickedGroup} onChange={setPickedGroup}>
              <option value="" disabled>Choose an access group</option>
              {groups?.filter((g) => g.id !== 'black_hole').map((g) => <option key={g.id} value={g.id}>{g.spec.name}</option>)}
            </Select>
          </Section>
        </>
      )}
      {network != null && (
        <Section title="Address">
          <Field label="Address" value={address} onChange={setAddress} prefix={network} inputMode={onlyNumber(network)} />
        </Section>
      )}
    </BottomSheet>
  )
}

function Select({ label, value, onChange, children }: { label: string; value: string; onChange: (value: string) => void; children: ReactNode }) {
  return (
    <select
      aria-label={label}
      value={value}
      onChange={(e) => onChange(e.target.value)}
      // The clear border keeps the browser's own arrow off the edge.
      className="min-h-12 w-full rounded-xl border-r-12 border-transparent bg-white pl-2 text-base shadow-sm outline-none focus:ring-2 focus:ring-blue-500"
    >
      {children}
    </select>
  )
}

/** A field of the new address; `prefix` stands in front of what is typed. */
function Field({ label, value, onChange, prefix, ...input }: { label: string; value: string; onChange: (value: string) => void; prefix?: string; placeholder?: string; maxLength?: number; inputMode?: 'numeric' }) {
  const id = useId()
  return (
    <div className="flex items-center rounded-xl bg-white px-3 shadow-sm ring-2 ring-transparent focus-within:ring-blue-500">
      {prefix && <label htmlFor={id} className="shrink-0 text-base text-slate-400">{prefix}</label>}
      <input
        id={id}
        aria-label={label}
        value={value}
        {...input}
        autoComplete="off"
        autoCapitalize="off"
        spellCheck={false}
        onChange={(e) => onChange(e.target.value)}
        className="min-h-12 w-full min-w-0 bg-transparent text-base outline-none placeholder:text-slate-400"
      />
    </div>
  )
}
