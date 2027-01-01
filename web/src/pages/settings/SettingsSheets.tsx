// The Settings tab's actions, each in a bottom sheet of its own (pages/settings/SettingsTab.tsx), so
// what it asks for is in front of the owner, over the page, whatever the page was scrolled to (#128).
// Each sheet's head is the action's icon and name, then a line on what it does, its fields, and its
// action bar: the button that does it, and Cancel. Cancel, the drag handle, a tap on the backdrop or
// Esc dismiss it, and nothing has changed: what was typed goes with the sheet.
//
// - **Download configuration** asks how much the file holds, everything or the settings alone
//   (system/HowMuch.tsx), and for the admin password, since the file is encrypted with it; the
//   browser then saves the file, and the sheet closes.
// - **Restart** asks nothing more: "Restart now" ("Restart now · the session is lost" on the stick,
//   which keeps nothing in memory). Once the router has answered, the sheet says "Restarting…" with a
//   spinner, and stays (there is nothing to cancel) while the box is down, as the banner says too.
//   Once the router answers again, the page loads afresh onto the Home tab by itself, so it never
//   looks stale; a router never lost within 10 seconds (the simulator, whose core goes on) answered
//   all along, and the page loads the same way. Off the stick, everything is kept, the session too.
// - **Upgrade to 1.2.0** (one per upgrade file on a USB stick that the router takes, #315) says only
//   "The router restarts.": "Upgrade" sends it and closes the sheet; the upgrade's own page then
//   takes the screen, with Cancel, until the router is back from its restart (system/UpgradePage.tsx).
// - **Go back to 1.1.0** (while the other slot holds the version the box ran before) says "Settings
//   changed since the upgrade are lost.", or, while the version running is on trial, "The router
//   restarts.": "Go back", red when settings are lost; then "Restarting…" as Restart's sheet does.
// - **Change admin password** (#489) asks for the current one and the new one: "Change password". The
//   sheet closes, this browser stays signed in, and every other one signs in again.
// - **Wi-Fi country** (only on a box with a radio of its own, #274) shows the country the box is in, or
//   the one the time zone suggests, in a picker: "Change country" sends another, which the router's own
//   radio follows at once, under the confirm window, and closes the sheet.
// - **Router's Wi-Fi** (its switch on the Settings tab, #504) asks before it turns off what a device may
//   reach the router by: "Turn off", under the confirm window. It turns on at the switch alone.
// - **Install on this box** (only while the router runs live from the USB stick and a disk can take
//   it) names the disk, or lists them to pick one (a long press or hover shows its technical line),
//   says the current setup is kept, and asks for the admin password: a red "Erase and install". Once
//   the router accepts it, the page follows the install to "Remove the USB stick to finish"
//   (system/InstallPage.tsx).
// - **Restore a configuration** asks for the file, how much of it to restore, and the admin password (and the file's own password
//   only when the admin password doesn't open it): "Restore", blue, since it erases nothing. Once the
//   router accepts it, the file's configuration is a new entry in History, pending as a rollback is:
//   the page signs in again and loads afresh onto the Home tab, which confirms it
//   (system/useRestore.tsx).
// - **Factory reset** asks for the admin password: a red "Erase and shut down". Once the appliance
//   accepts it, the page shows only that the router is erasing everything and shutting down
//   (system/ShutDownPage.tsx).
//
// A button says what it still needs ("Download · needs the password"). A wrong password outlines its
// field red and says so over the screen ("Incorrect admin password."), as every refusal does
// (api/write.ts), and the sheet stays open.
import { useEffect, useState, type FormEvent, type ReactNode } from 'react'
import { changePassword, isLongEnough, MIN_PASSWORD } from '../../api/account'
import { api, isUnreachable } from '../../api/client'
import { useLive, useReachable } from '../../api/live'
import { IN_PLACE, write, type Refusal } from '../../api/write'
import { loadHome } from '../../daily/loadHome'
import type { SheetProps } from '../../ui/sheets'
import { download } from '../../system/configuration'
import { DiskChoice } from '../../system/DiskChoice'
import { HowMuch } from '../../system/HowMuch'
import { install, setInstalling, type InstallDisk } from '../../system/install'
import { upgrade } from '../../system/firmware'
import { shutDown } from '../../system/shutDown'
import { useRestore } from '../../system/useRestore'
import type { Action } from '../../ui/ActionBar'
import { BottomSheet } from '../../ui/BottomSheet'
import { AccountName, PasswordField } from '../../ui/PasswordField'
import { CountryPicker } from '../../wifi/CountryPicker'

/** Each action's icon, on its row and at the head of its sheet. */
export const ICON = { download: '💾', restart: '🔄', password: '🔑', version: '📦', upgrade: '⬆️', goBack: '↩️', releases: '📡', automatic: '🌙', country: '🌍', wifi: '🛜', timeZone: '🕒', traffic: '📶', install: '💽', restore: '📥', factoryReset: '🗑️' }

/** A sheet's head (the action's icon and name), what the action does (unless its fields say it), its fields, and what is pinned over its action bar (`bar`). */
function Sheet({ icon, label, says, actions, bar, open, onClose, children }: SheetProps & { icon: string; label: string; says?: ReactNode; actions: Action[]; bar?: ReactNode; children?: ReactNode }) {
  return (
    <BottomSheet open={open} onClose={onClose} label={label} actions={actions} bar={bar}>
      <div className="flex items-center gap-3">
        <span className="text-4xl" aria-hidden="true">{icon}</span>
        <h2 className="min-w-0 text-xl font-semibold break-words">{label}</h2>
      </div>
      {says && <p className="mt-3 px-1 text-slate-700">{says}</p>}
      {children && <div className="mt-4">{children}</div>}
    </BottomSheet>
  )
}

/** Cancel: it dismisses the sheet, and sends nothing. */
const CANCEL: Action = { label: 'Cancel', leaves: true }

/**
 * The admin password a sheet asks for: its field, in a form with the id `form` that the sheet's
 * primary button submits, and that button's state. `send` sends what the password confirms, through
 * `write()`, which shows every refusal over the screen, and answers the refusal, if any: a wrong
 * password outlines the field red as well.
 */
function useAdminPassword(form: string, send: (password: string) => Promise<Refusal | undefined>) {
  const [password, setPassword] = useState('')
  const [wrong, setWrong] = useState(false)
  const [pending, setPending] = useState(false)

  const submit = async (event: FormEvent) => {
    event.preventDefault()
    if (!password || pending) return
    setPending(true)
    try {
      const refusal = await send(password)
      if (refusal?.code === 'wrong_password') setWrong(true)
    } finally {
      setPending(false)
    }
  }

  const field = (
    <PasswordField
      label="Admin password"
      placeholder="Admin password"
      value={password}
      onChange={(value) => {
        setPassword(value)
        setWrong(false)
      }}
      autoComplete="current-password"
      invalid={wrong}
    />
  )
  /** The form around `fields`, which the password field ends. */
  const wrap = (fields?: ReactNode) => (
    <form id={form} onSubmit={submit} className="flex flex-col gap-3">
      <AccountName />
      {fields}
      {field}
    </form>
  )
  /** The primary button's label: what it still needs, if anything. */
  const needs = (label: string) => (password ? label : `${label} · needs the password`)
  return { ready: !!password, pending, wrap, needs }
}

export function DownloadSheet({ open, onClose }: SheetProps) {
  const [everything, setEverything] = useState(true)
  const admin = useAdminPassword('download', async (password) => {
    const refusal = await download(password, everything)
    if (!refusal) onClose()
    return refusal
  })
  const save: Action = { label: admin.needs('Download'), primary: true, disabled: !admin.ready, pending: admin.pending, form: 'download' }
  return (
    <Sheet open={open} onClose={onClose} icon={ICON.download} label="Download configuration" actions={[save, CANCEL]}
      says="The file is locked with the admin password: you need it to restore the file.">
      {admin.wrap(
        <HowMuch
          label="What the file holds"
          everything={everything}
          onChange={setEverything}
          says={everything ? 'With the traffic history, floor plans and plugin sign-ins. A router restored from it signs in as this one.' : 'Without the traffic history, floor plans and plugin sign-ins.'}
        />,
      )}
    </Sheet>
  )
}

/**
 * How long the page waits, once the router answered a restart, to lose it, in milliseconds. A box
 * stops its core within a few seconds of being told to restart; one whose core goes on through the
 * restart (the simulator, whose HAL alone starts again) has answered all along.
 */
const LOST_WITHIN = 10_000

/**
 * Once `restarting`, the page waits for the router to go down and answer again, then loads afresh onto
 * the Home tab; a router not lost within `LOST_WITHIN` answered all along, and the page loads the same
 * way.
 */
export function useLoadHomeOnceBack(restarting: boolean) {
  const reachable = useReachable()
  const [lost, setLost] = useState(false)
  if (restarting && !reachable && !lost) setLost(true)

  useEffect(() => {
    if (restarting && lost && reachable) loadHome()
  }, [restarting, lost, reachable])
  useEffect(() => {
    if (!restarting || lost) return
    const t = setTimeout(loadHome, LOST_WITHIN)
    return () => clearTimeout(t)
  }, [restarting, lost])
}

/** Restarting, a sheet stays until the page loads afresh: there is nothing to cancel. */
const RESTARTING: Action = { label: 'Restarting…', primary: true, disabled: true, pending: true }

export function RestartSheet({ live, open, onClose }: SheetProps & { live: boolean }) {
  const [restarting, setRestarting] = useState(false)
  useLoadHomeOnceBack(restarting)

  // The answer may be lost as the box goes down, which is no refusal: the banner then says the page
  // can't reach the router, until it is back.
  const restart = async () => {
    const { refusal } = await write(api.POST('/api/v1/system/restart'), { report: (refusal) => !isUnreachable(refusal) })
    if (refusal && !isUnreachable(refusal)) return
    setRestarting(true)
  }
  const now: Action = { label: live ? 'Restart now · the session is lost' : 'Restart now', primary: true, onClick: restart }
  const says = live
    ? 'The router runs from the USB stick and keeps nothing across a restart: download the configuration first to keep it.'
    : 'The router restarts, keeping everything. The network is down until it is back.'
  return (
    <Sheet open={open} onClose={restarting ? () => {} : onClose} icon={ICON.restart} label="Restart" says={says} actions={restarting ? [RESTARTING] : [now, CANCEL]} />
  )
}

/** Upgrade to `version` from the upgrade file `file`: once the router has started it, the sheet closes, and the upgrade's page follows it (system/UpgradePage.tsx). */
export function UpgradeSheet({ file, version, open, onClose }: SheetProps & { file: string; version: string }) {
  const send = async () => {
    const { data } = await write(upgrade(file))
    if (data) onClose()
  }
  const go: Action = { label: 'Upgrade', primary: true, onClick: send }
  return <Sheet open={open} onClose={onClose} icon={ICON.upgrade} label={`Upgrade to ${version}`} says="The router restarts." actions={[go, CANCEL]} />
}

/** Go back to `version`, the one the box ran before: on `trial`, a restart, which falls back. */
export function GoBackSheet({ version, trial, open, onClose }: SheetProps & { version: string; trial: boolean }) {
  const [restarting, setRestarting] = useState(false)
  useLoadHomeOnceBack(restarting)
  // As a restart's, the answer may be lost as the box goes down.
  const back = async () => {
    const { refusal } = await write(api.POST('/api/v1/system/firmware/back'), { report: (refusal) => !isUnreachable(refusal) })
    if (refusal && !isUnreachable(refusal)) return
    setRestarting(true)
  }
  const go: Action = { label: 'Go back', primary: true, tone: trial ? undefined : 'danger', onClick: back }
  const says = trial ? 'The router restarts.' : 'Settings changed since the upgrade are lost.'
  return (
    <Sheet open={open} onClose={restarting ? () => {} : onClose} icon={ICON.goBack} label={`Go back to ${version}`} says={says} actions={restarting ? [RESTARTING] : [go, CANCEL]} />
  )
}

export function ChangePasswordSheet({ open, onClose }: SheetProps) {
  const [current, setCurrent] = useState('')
  const [password, setPassword] = useState('')
  const [refused, setRefused] = useState<'current' | 'new' | null>(null)
  const [pending, setPending] = useState(false)
  const long = isLongEnough(password)

  const submit = async (event: FormEvent) => {
    event.preventDefault()
    if (!current || !long || pending) return
    setPending(true)
    try {
      const { refusal } = await write(changePassword(password, current))
      if (!refusal) return onClose()
      if (refusal.code === 'wrong_password') setRefused('current')
      else if (refusal.code.startsWith('password_')) setRefused('new')
    } finally {
      setPending(false)
    }
  }
  const typed = (set: (value: string) => void) => (value: string) => {
    set(value)
    setRefused(null)
  }

  const needs = !current ? ' · needs the current one' : !long ? ` · needs ${MIN_PASSWORD} characters` : ''
  const change: Action = { label: `Change password${needs}`, primary: true, disabled: !!needs, pending, form: 'change-password' }
  return (
    <Sheet open={open} onClose={onClose} icon={ICON.password} label="Change admin password" says="Every other browser is signed out." actions={[change, CANCEL]}>
      <form id="change-password" onSubmit={submit} className="flex flex-col gap-3">
        <AccountName />
        <div>
          <p className="mb-1 px-1 text-sm text-slate-600" aria-hidden="true">Current password</p>
          <PasswordField label="Current password" value={current} onChange={typed(setCurrent)} autoComplete="current-password" invalid={refused === 'current'} />
        </div>
        <div>
          <p className="mb-1 px-1 text-sm text-slate-600" aria-hidden="true">New password</p>
          <PasswordField label="New password" value={password} onChange={typed(setPassword)} autoComplete="new-password" invalid={refused === 'new'} />
        </div>
      </form>
    </Sheet>
  )
}

export function CountrySheet({ open, onClose }: SheetProps) {
  const wifi = useLive('wifi')?.[0]
  const [picked, setPicked] = useState<string | null>(null)
  if (!wifi) return null
  const saved = wifi.spec.country ?? ''
  const shown = picked ?? (saved || wifi.status.suggested_country || '')
  const changed = shown !== '' && shown !== saved
  const apply = async () => {
    const { data } = await write(api.PATCH('/api/v1/wifi', { body: { spec: { country: shown } } }), IN_PLACE)
    if (data) onClose()
  }
  const change: Action = { label: 'Change country', primary: true, disabled: !changed, onClick: apply }
  return (
    <Sheet open={open} onClose={onClose} icon={ICON.country} label="Wi-Fi country" actions={[change, CANCEL]}
      bar={changed && <p className="text-sm text-slate-700" role="status">Devices on the router’s own Wi-Fi reconnect. Unless a signed-in device reaches Wrenway within 90 seconds, the change reverts.</p>}>
      <CountryPicker value={shown} onChange={setPicked} />
    </Sheet>
  )
}

/** Has the router's own radio serve the Wi-Fi, or not; true once the appliance took it. */
export async function setRouterWifi(on_router: boolean): Promise<boolean> {
  return !!(await write(api.PATCH('/api/v1/wifi', { body: { spec: { on_router } } }))).data
}

export function WifiOffSheet({ open, onClose }: SheetProps) {
  const off: Action = { label: 'Turn off', primary: true, onClick: async () => void ((await setRouterWifi(false)) && onClose()) }
  return (
    <Sheet open={open} onClose={onClose} icon={ICON.wifi} label="Turn off the router's Wi-Fi" actions={[off, CANCEL]}
      says="Stay connected another way. Unless a signed-in device reaches Wrenway within 90 seconds, the Wi-Fi turns on again." />
  )
}

export function InstallSheet({ disks, open, onClose }: SheetProps & { disks: InstallDisk[] }) {
  const [chosen, setChosen] = useState<string | null>(null)
  // One disk needs no choice.
  const disk = disks.length === 1 ? disks[0] : disks.find((d) => d.id === chosen)
  const admin = useAdminPassword('install', async (password) => {
    if (!disk) return undefined
    const { data, refusal } = await write(install(disk.id, password))
    if (data) setInstalling({ job: data.id, disk: disk.name })
    return refusal
  })
  const label = disk ? admin.needs('Erase and install') : 'Erase and install · choose a disk'
  const erase: Action = { label, primary: true, tone: 'danger', disabled: !disk || !admin.ready, pending: admin.pending, form: 'install' }
  return (
    <Sheet open={open} onClose={onClose} icon={ICON.install} label="Install on this box" actions={[erase, CANCEL]}>
      {admin.wrap(
        <>
          <DiskChoice disks={disks} chosen={chosen} onChoose={setChosen} />
          <p className="text-slate-700">Your current setup is kept: the router starts from its disk as it is now.</p>
        </>,
      )}
    </Sheet>
  )
}

export function RestoreSheet({ live, open, onClose }: SheetProps & { live: boolean }) {
  const restore = useRestore({ path: '/api/v1/system/restore', form: 'restore', passwordLabel: 'Admin password', action: 'Restore' })
  const go: Action = { label: restore.label, primary: true, disabled: !restore.ready, pending: restore.pending, form: 'restore' }
  const says = `The router's configuration becomes what the file holds, as a new entry in History${live ? ', for this session only' : ''}.`
  return (
    <Sheet open={open} onClose={onClose} icon={ICON.restore} label="Restore a configuration" says={says} actions={[go, CANCEL]}>
      {restore.fields}
    </Sheet>
  )
}

export function FactoryResetSheet({ open, onClose }: SheetProps) {
  const admin = useAdminPassword('factory-reset', async (password) => {
    const { refusal } = await write(api.POST('/api/v1/system/factory-reset', { body: { password } }))
    if (!refusal) shutDown()
    return refusal
  })
  const erase: Action = { label: admin.needs('Erase and shut down'), primary: true, tone: 'danger', disabled: !admin.ready, pending: admin.pending, form: 'factory-reset' }
  return (
    <Sheet open={open} onClose={onClose} icon={ICON.factoryReset} label="Factory reset" actions={[erase, CANCEL]}
      says="The router erases everything but its installed version, and then shuts down.">
      {admin.wrap()}
    </Sheet>
  )
}
