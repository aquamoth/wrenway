// The Settings tab, last in the tab bar (⚙️): the appliance itself, which the owner restarts, saves,
// restores or returns to first boot here (docs/design/first-boot.md: Factory reset, and The
// configuration file). The router's sheet on the Network tab shows it too.
//
// One page that scrolls as a whole, with no action bar of its own (#128):
//
// - **The firmware** first (docs/design/upgrades.md, #315): the version running ("Wrenway 1.1.0"),
//   with one status line while there is something to say: "1.2.0 is on trial", or "1.2.0 didn't pass
//   its trial"; else what it knows of new releases, which it looks for as the tab opens: "Up to date",
//   or that it couldn't look. Under it "Upgrade to 1.2.0" for a release newer than it, a row for each upgrade file on a USB stick that the router takes, "Upgrade to
//   1.2.0", and a line for each it refuses ("wrenway-1.2.0-x86-64.img.zst is for another router"),
//   and "Go back to 1.1.0" while the other slot holds the version before. The router doesn't say when
//   a stick comes or goes, so the tab asks every few seconds (system/firmware.ts). While an upgrade
//   writes, and the router restarts into it, the upgrade's own page is shown in place of the tabs
//   (system/UpgradePage.tsx). Home says the same in its firmware cards (pages/home/FirmwareCards.tsx),
//   but for a new release. Then what is set for it (#399): which releases it follows (Stable, Nightly
//   or Canary), and Automatic updates, for the router, its plugins and the
//   switches and access points it adopted, and while it is on, Update at, the time of day they do (#475).
// - **The everyday rows** next: Download configuration, Restart, Change admin password (#489), Router's Wi-Fi on a box with a
//   radio of its own, which turns it off and on (#504), and while it is on, Wi-Fi country (#274), Plugins, which opens the list of them (#368, plugins/PluginsSheet.tsx; not on
//   a router that takes none: one on the stick, or a small box), Time zone, the router's, which everything told by the time of day
//   goes by (#475, system/TimeZoneField.tsx), and Traffic in, Mbit/s or MB/s, which this device alone keeps (#341,
//   ui/trafficUnit.ts).
// - **The danger zone** last, a card outlined red that says what installing, restoring and a factory
//   reset erase or replace before anything is tapped, with a red row for each: Install on this box
//   (only while the router runs live from the USB stick and a disk can take it), Restore a
//   configuration and Factory reset.
// - **Open-source licences** under it all, a quiet link, not a row: it opens the third-party notices,
//   the web UI's and the router programs', in a tab of their own (/third-party-notices.txt, #343).
//
// Each row opens its action's bottom sheet, which asks for what it needs and does it
// (SettingsSheets.tsx).
//
// On the stick, nothing is kept across a restart or a power-off: Restart says the session is lost,
// and a restore there is for this session only, as the danger zone says.
//
// None is in History but the restore, which is pending until a page confirms it: a restart changes
// nothing, a download neither, and a factory reset erases History too.
import { useId, type ReactNode } from 'react'
import { useLive } from '../../api/live'
import { PluginsSheet } from '../../plugins/PluginsSheet'
import { PLUGIN_ICON } from '../../plugins/stage'
import { useOpenSheet } from '../../ui/sheets'
import { AutomaticUpdates, UpdateTime } from '../../system/AutomaticUpdates'
import { REFUSED, releasesLine, useFirmware, type FirmwareSpec, type Ring } from '../../system/firmware'
import { useSystem } from '../../system/install'
import { useTimeZone } from '../../system/timeZone'
import { TimeZoneField } from '../../system/TimeZoneField'
import { cx } from '../../ui/cx'
import { usePending } from '../../ui/pending'
import { Segmented } from '../../ui/Segmented'
import { useSend } from '../../ui/send'
import { Switch } from '../../ui/Switch'
import { setTrafficUnit, TRAFFIC_UNITS, useTrafficUnit } from '../../ui/trafficUnit'
import { ChangePasswordSheet, CountrySheet, DownloadSheet, FactoryResetSheet, GoBackSheet, ICON, InstallSheet, RestartSheet, RestoreSheet, setRouterWifi, UpgradeSheet, WifiOffSheet } from './SettingsSheets'

/** A row that opens an action's sheet: its icon, its name, and a chevron; red in the danger zone. */
function ActionRow({ icon, label, danger = false, onOpen }: { icon: string; label: string; danger?: boolean; onOpen: () => void }) {
  return (
    <li>
      <button
        type="button"
        onClick={(e) => {
          e.currentTarget.blur()
          onOpen()
        }}
        className={cx('flex min-h-14 w-full items-center gap-3 py-2 text-left', danger ? 'font-semibold text-red-600 active:bg-red-50' : 'font-medium active:bg-slate-50')}
      >
        <span className="w-8 text-center text-2xl" aria-hidden="true">{icon}</span>
        <span className="min-w-0 flex-1">{label}</span>
        <span className={cx('text-xl', danger ? 'text-red-300' : 'text-slate-300')} aria-hidden="true">›</span>
      </button>
    </li>
  )
}

function Rows({ children, danger = false, className }: { children: ReactNode; danger?: boolean; className?: string }) {
  return <ul className={cx('divide-y', danger ? 'mt-3 divide-red-100' : 'divide-slate-100 rounded-2xl bg-white px-3 py-1 shadow-sm', className)}>{children}</ul>
}

/** A line in a list that opens nothing: an icon's room, and its words. */
function Line({ children }: { children: ReactNode }) {
  return (
    <li className="flex min-h-12 items-center gap-3 py-2 text-slate-700">
      <span className="w-8" aria-hidden="true" />
      <span className="min-w-0 flex-1 break-words">{children}</span>
    </li>
  )
}

/** The version running, what is going on with it, and the upgrades and going back the router offers. */
function FirmwareRows({ version: told, plugins }: { version?: string; plugins: boolean }) {
  const openSheet = useOpenSheet()
  const { firmware, spec, save } = useFirmware({ looks: true })
  const other = firmware?.other

  const fellBack = !firmware?.trial && other?.state === 'failed'
  let status: ReactNode = null
  if (firmware?.trial) status = `${firmware.version} is on trial`
  else if (fellBack) status = `${other.version} didn't pass its trial`
  else if (firmware?.releases && spec) status = releasesLine(firmware.releases, spec.ring)

  const busy = !!firmware?.upgrade
  const files = firmware?.upgradeable ? firmware.files : []
  const offered = busy || firmware?.trial ? [] : files.filter((f) => !f.refused)
  const refused = files.filter((f) => f.refused)
  const newest = firmware?.releases?.newest
  // One on a stick already is offered once.
  const release = !busy && !firmware?.trial && newest?.compared === 'newer' && !offered.some((f) => f.version === newest.version) ? newest : null
  const back = !busy && other?.state === 'previous' ? other.version : null
  const version = firmware?.version || told
  return (
    <Rows>
      <li className="flex min-h-14 items-center gap-3 py-2">
        <span className="w-8 text-center text-2xl" aria-hidden="true">{ICON.version}</span>
        <span className="min-w-0 flex-1">
          <span className="block font-medium">{version ? `Wrenway ${version}` : 'Wrenway'}</span>
          {status && <span className={cx('block text-sm', fellBack ? 'font-semibold text-red-700' : 'text-slate-600')}>{status}</span>}
        </span>
      </li>
      {release && <ActionRow icon={ICON.upgrade} label={`Upgrade to ${release.version}`} onOpen={() => openSheet((sheet) => <UpgradeSheet file={release.id} version={release.version} {...sheet} />)} />}
      {offered.map((f) => (
        <ActionRow key={f.id} icon={ICON.upgrade} label={`Upgrade to ${f.version}`} onOpen={() => openSheet((sheet) => <UpgradeSheet file={f.id} version={f.version} {...sheet} />)} />
      ))}
      {refused.map((f) => (
        <Line key={f.id}>{`${f.name} ${REFUSED[f.refused!]}`}</Line>
      ))}
      {back && firmware && <ActionRow icon={ICON.goBack} label={`Go back to ${back}`} onOpen={() => openSheet((sheet) => <GoBackSheet version={back} trial={firmware.trial} {...sheet} />)} />}
      {firmware?.upgradeable && spec && <RingRow ring={spec.ring} save={save} />}
      {(firmware?.upgradeable || plugins) && spec && (
        <li className="flex min-h-14 items-center gap-3 py-2">
          <span className="w-8 text-center text-2xl" aria-hidden="true">{ICON.automatic}</span>
          <AutomaticUpdates spec={spec} save={save} />
        </li>
      )}
      {(firmware?.upgradeable || plugins) && spec?.automatic && (
        <li className="flex min-h-14 items-center gap-3 py-2">
          <span className="w-8" aria-hidden="true" />
          <UpdateTime spec={spec} save={save} />
        </li>
      )}
    </Rows>
  )
}

const RINGS = { Stable: 'stable', Nightly: 'nightly', Canary: 'canary' } as const satisfies Record<string, Ring>
type RingName = keyof typeof RINGS
const RING_NAMES = Object.keys(RINGS) as RingName[]

/** Which releases the router follows: a choice of three, saved at a tap. */
function RingRow({ ring, save }: { ring: Ring; save: (change: Partial<FirmwareSpec>) => Promise<boolean> }) {
  const label = useId()
  const { hint } = useSend()
  const [chosen, step] = usePending(ring, (ring) => save({ ring }))
  return (
    <li className="flex gap-3 py-3">
      <span className="w-8 text-center text-2xl" aria-hidden="true">{ICON.releases}</span>
      <div className="min-w-0 flex-1">
        <div id={label} className="mb-2 font-medium">Releases</div>
        <Segmented aria-labelledby={label} options={RING_NAMES} value={RING_NAMES.find((name) => RINGS[name] === chosen) ?? 'Stable'} hint={hint} onChange={(name) => step(() => RINGS[name])} />
      </div>
    </li>
  )
}

/** The router's time zone: a picker, saved as it is chosen. */
function TimeZoneRow() {
  const { timeZone, save } = useTimeZone()
  if (!timeZone) return null
  return (
    <li className="flex min-h-14 items-center gap-3 py-2">
      <span className="w-8 text-center text-2xl" aria-hidden="true">{ICON.timeZone}</span>
      <TimeZoneField timeZone={timeZone} save={save} />
    </li>
  )
}

/** Whether the router's own radio serves the Wi-Fi: off asks first, since the owner may be on it. */
function RouterWifiRow({ on }: { on: boolean }) {
  const { hint } = useSend()
  const openSheet = useOpenSheet()
  const [shown, step] = usePending(on, setRouterWifi)
  return (
    <li className="flex min-h-14 items-center gap-3 py-2">
      <span className="w-8 text-center text-2xl" aria-hidden="true">{ICON.wifi}</span>
      <span className="min-w-0 flex-1 font-medium">{ROUTER_WIFI}</span>
      <Switch label={ROUTER_WIFI} on={shown} has={on} hint={hint} onChange={(on) => (on ? step(() => true) : openSheet((sheet) => <WifiOffSheet {...sheet} />))} />
    </li>
  )
}

const ROUTER_WIFI = "Router's Wi-Fi"

/** Which unit this device shows traffic in: a choice of two, set at a tap. */
function TrafficUnitRow() {
  const label = useId()
  const unit = useTrafficUnit()
  return (
    <li className="flex min-h-14 items-center gap-3 py-2">
      <span className="w-8 text-center text-2xl" aria-hidden="true">{ICON.traffic}</span>
      <span id={label} className="min-w-0 flex-1 font-medium">
        Traffic in
      </span>
      <Segmented aria-labelledby={label} options={TRAFFIC_UNITS} value={unit} onChange={setTrafficUnit} />
    </li>
  )
}

export function SettingsTab() {
  const heading = useId()
  const openSheet = useOpenSheet()
  const system = useSystem()
  const live = system?.live ?? false
  const disks = system?.disks ?? []
  const plugins = system?.plugins ?? true
  const installable = live && disks.length > 0
  const wifi = useLive('wifi')?.[0]
  const radio = !!wifi?.status.built_in
  const serves = wifi?.spec.on_router !== false

  return (
    <div>
      <h1 className="mt-6 mb-3 text-2xl font-bold">Settings</h1>
      <FirmwareRows version={system?.version} plugins={!!system?.plugins} />
      <Rows className="mt-4">
        <ActionRow icon={ICON.download} label="Download configuration" onOpen={() => openSheet((sheet) => <DownloadSheet {...sheet} />)} />
        <ActionRow icon={ICON.restart} label="Restart" onOpen={() => openSheet((sheet) => <RestartSheet live={live} {...sheet} />)} />
        <ActionRow icon={ICON.password} label="Change admin password" onOpen={() => openSheet((sheet) => <ChangePasswordSheet {...sheet} />)} />
        {radio && <RouterWifiRow on={serves} />}
        {radio && serves && <ActionRow icon={ICON.country} label="Wi-Fi country" onOpen={() => openSheet((sheet) => <CountrySheet {...sheet} />)} />}
        {plugins && <ActionRow icon={PLUGIN_ICON} label="Plugins" onOpen={() => openSheet((sheet) => <PluginsSheet {...sheet} />)} />}
        <TimeZoneRow />
        <TrafficUnitRow />
      </Rows>
      <section aria-labelledby={heading} className="mt-8 rounded-2xl bg-white p-4 shadow-sm ring-2 ring-red-500">
        <h2 id={heading} className="text-xs font-bold tracking-wide text-red-700 uppercase">Danger zone</h2>
        {installable && (
          <p className="mt-2 text-slate-700">
            Installing on this box erases {disks.length === 1 ? disks[0].name : 'the disk you choose'} and installs Wrenway on it. Your current setup is kept: the router starts from its disk as it is now.
          </p>
        )}
        <p className="mt-2 text-slate-700">
          Restoring a configuration replaces the router's configuration with what the file holds, as a new entry in History{live ? ', for this session only' : ''}. It reverts unless a page reaches the router afterwards.
        </p>
        <p className="mt-2 text-slate-700">
          A factory reset erases the router's configuration, accounts, sessions, agent grants, certificate, logs and statistics. Only its installed version stays. Then it shuts down, ready to hand on, and starts at first boot when it is turned on again.
        </p>
        <Rows danger>
          {installable && <ActionRow danger icon={ICON.install} label="Install on this box" onOpen={() => openSheet((sheet) => <InstallSheet disks={disks} {...sheet} />)} />}
          <ActionRow danger icon={ICON.restore} label="Restore a configuration" onOpen={() => openSheet((sheet) => <RestoreSheet live={live} {...sheet} />)} />
          <ActionRow danger icon={ICON.factoryReset} label="Factory reset" onOpen={() => openSheet((sheet) => <FactoryResetSheet {...sheet} />)} />
        </Rows>
      </section>
      <a href="/third-party-notices.txt" target="_blank" rel="noopener noreferrer" className="mt-6 mb-2 block py-3 text-center text-sm text-slate-500 active:text-slate-700">
        Open-source licences
      </a>
    </div>
  )
}
