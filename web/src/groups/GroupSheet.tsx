// One access group in a bottom sheet, grown from the group page of prototype/daily-phone-ui (variant
// A): its head (its icon, which opens the icon picker, and its name, renamed in place unless the appliance keeps the name fixed), its pause
// button, a word on what the group is for, a row with its traffic now, which opens its traffic (#386), one with the sites used the longest today, which opens them (#390), a row for each plugin that filters it (#383), what it may connect to and how fast its devices may download and upload (#472, #454), its devices, each opening its own sheet over this one, and
// its technical details behind a disclosure (its subnet and VLAN ID, edited in place, to fit a network
// or a switch already set up). A group the owner created has Delete group in its action bar, which asks
// where its devices go in a confirmation dialog before it deletes the group (./DeleteGroupDialog.tsx).
// Each part is a component of its own, in the order the sheet shows them; a control for the group goes
// in under the head, and a section of its own (such as its schedules) above its devices.
import { useId, useState } from 'react'
import { api, MAX_NAME, type Group } from '../api/client'
import { IN_PLACE, write } from '../api/write'
import type { SheetProps } from '../ui/sheets'
import { DeviceList } from '../devices/DeviceList'
import { useShownDevices } from '../devices/shown'
import { useSchedules } from '../schedules/live'
import { ScheduleList } from '../schedules/ScheduleList'
import { BottomSheet } from '../ui/BottomSheet'
import { cx } from '../ui/cx'
import { InlineField } from '../ui/InlineField'
import { refuse } from '../ui/Refusal'
import { Section } from '../ui/Section'
import { AddDevice } from './AddDeviceSheet'
import { GroupConnections } from './Connections'
import { DeleteGroupDialog } from './DeleteGroupDialog'
import { GroupPause } from './GroupPause'
import { useGroup } from './live'
import { LIKELY_GROUP_ICONS, lookOf } from './look'
import { IconButton } from '../icons/IconButton'
import { GroupSites } from '../sites/SitesRow'
import { TrafficRow } from '../traffic/TrafficRow'
import { GroupFilters } from '../plugins/GroupFilters'

export function GroupSheet({ id, open, onClose }: SheetProps & { id: string }) {
  const group = useGroup(id)
  const [deleting, setDeleting] = useState(false)
  if (!group) return null
  // A built-in group can't be deleted.
  const actions = group.status.built_in ? undefined : [{ label: 'Delete group', local: true, onClick: () => setDeleting(true) }]
  return (
    <BottomSheet open={open} onClose={onClose} label={group.spec.name} actions={actions}>
      <GroupHead group={group} />
      <div className="mt-4">
        <GroupPause group={group} wide />
      </div>
      <GroupAbout group={group} />
      <TrafficRow of={{ kind: 'group', id }} />
      <GroupSites group={group} />
      <GroupFilters group={group} />
      <GroupSchedules group={group} />
      <GroupConnections group={group} />
      <GroupLimit group={group} what="download" />
      <GroupLimit group={group} what="upload" />
      <GroupDevices group={group} />
      <GroupTechnical group={group} />
      <DeleteGroupDialog id={group.id} name={group.spec.name} open={deleting} onCancel={() => setDeleting(false)} onCloseSheet={onClose} />
    </BottomSheet>
  )
}

/** The schedules that cover the group, live, each opening its own sheet over this one; nothing while none does. */
function GroupSchedules({ group }: { group: Group }) {
  const schedules = useSchedules()?.filter((s) => s.spec.groups.includes(group.id))
  if (!schedules?.length) return null
  return (
    <Section title="Schedules">
      <ScheduleList schedules={schedules} empty="" />
    </Section>
  )
}

/** The group's icon and name: an inline field, or a plain heading for a group whose name is fixed. */
function GroupHead({ group }: { group: Group }) {
  const rename = async (name: string) => !(await write(api.PATCH('/api/v1/groups/{id}', { params: { path: { id: group.id } }, body: { spec: { name } } }), IN_PLACE)).refusal
  return (
    <div className="flex items-center gap-3">
      <IconButton current={group.spec.icon} fallback={lookOf(group.id).icon} likely={LIKELY_GROUP_ICONS} save={(icon) => saveIcon(group.id, icon)} />
      {group.status.fixed ? (
        <h2 className="min-w-0 flex-1 truncate px-3 text-xl font-semibold">{group.spec.name}</h2>
      ) : (
        <InlineField label="Name" value={group.spec.name} save={rename} maxLength={MAX_NAME} className="min-w-0 flex-1" />
      )}
    </div>
  )
}

/** Saves a group's icon, or `null` for its built-in look's; true once the appliance took it. */
const saveIcon = async (id: string, icon: string | null) => !(await write(api.PATCH('/api/v1/groups/{id}', { params: { path: { id } }, body: { spec: { icon } } }))).refusal

/** What the group is for, where the web UI has words for it, and for a fixed group, that it is. */
function GroupAbout({ group }: { group: Group }) {
  const { about } = lookOf(group.id)
  if (!about && !group.status.fixed) return null
  return (
    <p className="mt-4 rounded-2xl bg-white p-4 text-sm text-slate-600 shadow-sm">
      {about}
      {group.status.fixed && ' Built in: its name is fixed.'}
    </p>
  )
}

/** The groups whose speed isn't the owner's to limit: Untrusted keeps its throttle, and the Black hole reaches nothing. */
const LIMITED_ALREADY = ['untrusted', 'black_hole']

/** The two limits. `refused` is the appliance's words for one that isn't a limit (`invalid_download_limit` and
 *  `invalid_upload_limit`, crates/core/src/state/groups.rs): keep the two in step. */
const LIMITS = {
  download: { label: 'Download limit', field: 'download_limit_kbps', refused: 'A download limit is from 0.1 to 10000 Mbit/s.' },
  upload: { label: 'Upload limit', field: 'upload_limit_kbps', refused: 'An upload limit is from 0.1 to 10000 Mbit/s.' },
} as const

/** The most each of the group's devices may download from the internet, or upload to it; empty, that isn't limited. */
function GroupLimit({ group: { id, spec }, what }: { group: Group; what: keyof typeof LIMITS }) {
  if (LIMITED_ALREADY.includes(id)) return null
  const { label, field, refused } = LIMITS[what]
  const save = async (text: string) => {
    const mbps = Number(text.replace(',', '.'))
    // Only a number reaches the appliance, which says which ones it takes.
    if (!Number.isFinite(mbps) || mbps < 0) {
      refuse(refused)
      return false
    }
    const kbps = text === '' ? null : Math.round(mbps * 1000)
    return !(await write(api.PATCH('/api/v1/groups/{id}', { params: { path: { id } }, body: { spec: { [field]: kbps } } }))).refusal
  }
  const kbps = spec[field]
  return (
    <Section title={label}>
      <InlineField label={label} value={kbps == null ? '' : String(kbps / 1000)} save={save} optional whole inputMode="decimal" placeholder="None" unit="Mbit/s per device" />
    </Section>
  )
}

/** Every device in the group the web UI shows, live, with a code that adds another (./AddDeviceSheet.tsx). */
function GroupDevices({ group }: { group: Group }) {
  const devices = useShownDevices()?.filter((d) => d.spec.group === group.id)
  return (
    <Section title="Devices" action={<AddDevice group={group} />}>
      <DeviceList devices={devices} empty="No devices." />
    </Section>
  )
}

/**
 * The group's technical details, behind a disclosure, closed at first: its subnet and its VLAN ID, each an inline
 * field, to fit the group to a network or a switch already set up. A value the appliance refuses (one that clashes)
 * outlines its field red, and the appliance's words show in the notification bar.
 */
function GroupTechnical({ group }: { group: Group }) {
  const [open, setOpen] = useState(false)
  const id = useId()
  const change = async (spec: { subnet?: string; vlan?: number }) =>
    !(await write(api.PATCH('/api/v1/groups/{id}', { params: { path: { id: group.id } }, body: { spec } }))).refusal
  const changeVlan = async (text: string) => {
    // Only a number reaches the appliance, which says which ones it takes.
    if (!/^\d{1,9}$/.test(text)) {
      refuse(NOT_A_VLAN)
      return false
    }
    return change({ vlan: Number(text) })
  }
  return (
    <section className="mt-6">
      <button
        type="button"
        aria-expanded={open}
        aria-controls={id}
        onClick={() => setOpen(!open)}
        className="flex min-h-11 w-full items-center justify-between px-1 text-xs font-bold tracking-wide text-slate-500 uppercase"
      >
        Technical
        <span aria-hidden="true" className={cx('text-2xl leading-none transition-transform motion-reduce:transition-none', open && 'rotate-90')}>›</span>
      </button>
      {open && (
        <div id={id} className="flex flex-col gap-2">
          <TechnicalField label="Subnet" value={group.spec.subnet ?? ''} save={(subnet) => change({ subnet })} />
          <TechnicalField label="VLAN ID" value={group.spec.vlan?.toString() ?? ''} save={changeVlan} inputMode="numeric" />
        </div>
      )}
    </section>
  )
}

/** The appliance's words for a VLAN ID that isn't one (`invalid_vlan`, crates/core/src/state/groups.rs): keep the two in step. */
const NOT_A_VLAN = 'A VLAN ID is a number from 2 to 4094.'

/** One technical value, named above its inline field. */
function TechnicalField({ label, ...field }: { label: string } & Parameters<typeof InlineField>[0]) {
  return (
    <div>
      <div className="px-1 pb-1 text-sm font-semibold text-slate-500">{label}</div>
      <InlineField label={label} {...field} />
    </div>
  )
}
