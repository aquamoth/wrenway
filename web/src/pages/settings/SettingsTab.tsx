// The Settings tab, last in the tab bar (⚙️): the appliance itself, which the owner restarts, saves,
// restores or returns to first boot here (docs/design/first-boot.md: Factory reset, and The
// configuration file). The router's sheet on the Network tab shows it too.
//
// One page that scrolls as a whole, with no action bar of its own (#128):
//
// - **The firmware** first (docs/design/upgrades.md, #315): the version running ("Wrenway 1.1.0"),
//   with one status line while there is something to say: "Writing 1.2.0… 40%", "Restarting…" once
//   it is written, "1.2.0 couldn't be written", "1.2.0 is on trial", or "1.2.0 didn't pass its trial".
//   Under it a row for each upgrade file on a USB stick that the router takes, "Upgrade to 1.2.0",
//   and a line for each it refuses ("wrenway-1.2.0-x86-64.wwupdate is for another router"), and "Go
//   back to 1.1.0" while the other slot holds the version before. The router doesn't say when a stick
//   comes or goes, so the tab asks every few seconds (system/firmware.ts); it follows an upgrade's
//   percent live, on the `jobs` topic. Once the upgrade this page started is written, the page waits
//   for the router to restart and loads afresh, as after Restart.
// - **The everyday rows** next: Download configuration, Restart, and Wi-Fi country on a box with a
//   radio of its own (#274).
// - **The danger zone** last, a card outlined red that says what installing, restoring and a factory
//   reset erase or replace before anything is tapped, with a red row for each: Install on this box
//   (only while the router runs live from the USB stick and a disk can take it), Restore a
//   configuration and Factory reset.
//
// Each row opens its action's bottom sheet, which asks for what it needs and does it
// (SettingsSheets.tsx).
//
// On the stick, nothing is kept across a restart or a power-off: Restart says the session is lost,
// and a restore there is for this session only, as the danger zone says.
//
// None is in History but the restore, which is pending until a page confirms it: a restart changes
// nothing, a download neither, and a factory reset erases History too.
import { useId, useState, type ReactNode } from 'react'
import { useLive } from '../../api/live'
import { useOpenSheet } from '../../ui/sheets'
import { REFUSED, useFirmware } from '../../system/firmware'
import { useSystem } from '../../system/install'
import { cx } from '../../ui/cx'
import { Spinner } from '../../ui/Spinner'
import { CountrySheet, DownloadSheet, FactoryResetSheet, GoBackSheet, ICON, InstallSheet, RestartSheet, RestoreSheet, UpgradeSheet, useLoadHomeOnceBack } from './SettingsSheets'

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
function FirmwareRows({ version: told }: { version?: string }) {
  const openSheet = useOpenSheet()
  const firmware = useFirmware()
  const jobs = useLive('jobs')
  // The upgrade this page started, which it follows to its end.
  const [started, setStarted] = useState<string | null>(null)
  const mine = started ? jobs?.find((j) => j.id === started) : undefined
  const written = mine?.status.state === 'done'
  useLoadHomeOnceBack(written)
  const running = jobs ? jobs.find((j) => j.status.kind === 'upgrade' && j.status.state === 'running') : firmware?.upgrade
  const other = firmware?.other

  let status: ReactNode = null
  if (written) status = <>Restarting… <Spinner /></>
  else if (running) status = `Writing ${running.status.version}… ${running.status.progress.done}%`
  else if (mine?.status.state === 'failed') status = `${mine.status.version} couldn't be written`
  else if (firmware?.trial) status = `${firmware.version} is on trial`
  else if (other?.state === 'failed') status = `${other.version} didn't pass its trial`

  const busy = written || !!running
  const files = firmware?.upgradeable ? firmware.files : []
  const offered = busy || firmware?.trial ? [] : files.filter((f) => !f.refused)
  const refused = files.filter((f) => f.refused)
  const back = !busy && other?.state === 'previous' ? other.version : null
  const version = firmware?.version || told
  return (
    <Rows>
      <li className="flex min-h-14 items-center gap-3 py-2">
        <span className="w-8 text-center text-2xl" aria-hidden="true">{ICON.version}</span>
        <span className="min-w-0 flex-1">
          <span className="block font-medium">{version ? `Wrenway ${version}` : 'Wrenway'}</span>
          {status && <span className="block text-sm text-slate-600">{status}</span>}
        </span>
      </li>
      {offered.map((f) => (
        <ActionRow key={f.id} icon={ICON.upgrade} label={`Upgrade to ${f.version}`} onOpen={() => openSheet((sheet) => <UpgradeSheet file={f.id} version={f.version} onStarted={setStarted} {...sheet} />)} />
      ))}
      {refused.map((f) => (
        <Line key={f.id}>{`${f.name} ${REFUSED[f.refused!]}`}</Line>
      ))}
      {back && firmware && <ActionRow icon={ICON.goBack} label={`Go back to ${back}`} onOpen={() => openSheet((sheet) => <GoBackSheet version={back} trial={firmware.trial} {...sheet} />)} />}
    </Rows>
  )
}

export function SettingsTab() {
  const heading = useId()
  const openSheet = useOpenSheet()
  const system = useSystem()
  const live = system?.live ?? false
  const disks = system?.disks ?? []
  const installable = live && disks.length > 0
  const radio = !!useLive('wifi')?.[0]?.status.built_in

  return (
    <div>
      <h1 className="mt-6 mb-3 text-2xl font-bold">Settings</h1>
      <FirmwareRows version={system?.version} />
      <Rows className="mt-4">
        <ActionRow icon={ICON.download} label="Download configuration" onOpen={() => openSheet((sheet) => <DownloadSheet {...sheet} />)} />
        <ActionRow icon={ICON.restart} label="Restart" onOpen={() => openSheet((sheet) => <RestartSheet live={live} {...sheet} />)} />
        {radio && <ActionRow icon={ICON.country} label="Wi-Fi country" onOpen={() => openSheet((sheet) => <CountrySheet {...sheet} />)} />}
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
    </div>
  )
}
