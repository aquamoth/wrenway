// Every reserved address (#496), in a bottom sheet the Devices tab opens: a row for each, lowest first,
// with whose it is, which opens it, and "+ Reserve an address", which opens a sheet for a new one. The
// device may be offline, or one the router has never seen: that one is entered by its hardware address,
// with a name, and is in the access group its address is in once it turns up.
import { useEffect, useState, type ReactNode } from 'react'
import { api, isUnreachable, MAX_NAME, type Device, type ReservedAddress } from '../api/client'
import { useLive } from '../api/live'
import { IN_PLACE, write } from '../api/write'
import { GroupPill } from '../groups/GroupPill'
import { useGroup } from '../groups/live'
import { BottomSheet, dismissThen } from '../ui/BottomSheet'
import { ConfirmDialog } from '../ui/ConfirmDialog'
import { cx } from '../ui/cx'
import { InlineField } from '../ui/InlineField'
import { Section } from '../ui/Section'
import { useOpenSheet, type SheetProps } from '../ui/sheets'
import { DeviceIcon } from './DeviceIcon'
import { choices } from './reserved'
import { release, reserve, Waits } from './ReservedAddress'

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

/** One reserved address: whose it is, the address, changed in place, and Remove, which asks first. */
export function ReservedAddressSheet({ id, open, onClose }: SheetProps & { id: string }) {
  const reserved = useLive('reserved_addresses')?.find((r) => r.id === id)
  const device = useLive('devices')?.find((d) => d.id === reserved?.status.device)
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
        <InlineField label="Reserved address" value={ip_address} save={(ip) => reserve(id, ip)} whole />
        <Waits reserved={reserved} />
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
  const [hardwareAddress, setHardwareAddress] = useState('')
  const [name, setName] = useState('')
  const [address, setAddress] = useState('')
  const [refused, setRefused] = useState<string | null>(null)
  // Anything new makes the last refusal old news.
  useEffect(() => setRefused(null), [chosen, hardwareAddress, name, address])

  const unseen = chosen === NOT_SEEN
  const id = unseen ? hardwareAddress.trim() : chosen
  const needs = !chosen ? 'a device' : !id ? 'a hardware address' : !address.trim() ? 'an address' : null
  const make = async () => {
    const spec = { ip_address: address.trim(), ...(unseen && name.trim() ? { name: name.trim() } : {}) }
    const { refusal } = await write(api.PUT('/api/v1/reserved-addresses/{id}', { params: { path: { id } }, body: { spec } }), IN_PLACE)
    if (!refusal) onClose()
    else if (!isUnreachable(refusal)) setRefused(refusal.message)
  }
  const label = needs ? `Reserve · needs ${needs}` : refused ? `Reserve · ${refused}` : 'Reserve'
  const now = offered.find((c) => c.hardware_address === chosen)?.device.status.ip_address
  return (
    <BottomSheet open={open} onClose={onClose} label="Reserve an address" actions={[{ label, primary: true, disabled: !!needs, onClick: make }]}>
      <h2 className="px-1 text-xl font-semibold">Reserve an address</h2>
      <Section title="Device">
        <select
          aria-label="Device"
          value={chosen}
          onChange={(e) => setChosen(e.target.value)}
          // The clear border keeps the browser's own arrow off the edge.
          className="min-h-12 w-full rounded-xl border-r-12 border-transparent bg-white pl-2 text-base shadow-sm outline-none focus:ring-2 focus:ring-blue-500"
        >
          <option value="" disabled>Choose a device</option>
          <option value={NOT_SEEN}>One not seen yet</option>
          {offered.map((c) => <option key={c.hardware_address} value={c.hardware_address}>{c.label}</option>)}
        </select>
      </Section>
      {unseen && (
        <>
          <Section title="Hardware address">
            <Field label="Hardware address" value={hardwareAddress} onChange={setHardwareAddress} placeholder="02:00:00:00:00:01" />
          </Section>
          <Section title="Name">
            <Field label="Name" value={name} onChange={setName} placeholder="Optional" maxLength={MAX_NAME} />
          </Section>
        </>
      )}
      <Section title="Address">
        <Field label="Address" value={address} onChange={setAddress} placeholder={now ?? '192.168.42.20'} />
      </Section>
    </BottomSheet>
  )
}

function Field({ label, value, onChange, placeholder, maxLength }: { label: string; value: string; onChange: (value: string) => void; placeholder: string; maxLength?: number }) {
  return (
    <div className="rounded-xl bg-white px-3 shadow-sm ring-2 ring-transparent focus-within:ring-blue-500">
      <input
        aria-label={label}
        value={value}
        placeholder={placeholder}
        maxLength={maxLength}
        autoComplete="off"
        autoCapitalize="off"
        spellCheck={false}
        onChange={(e) => onChange(e.target.value)}
        className="min-h-12 w-full bg-transparent text-base outline-none placeholder:text-slate-400"
      />
    </div>
  )
}
