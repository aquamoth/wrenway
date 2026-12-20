// The first page of a router at first boot, after the doorway (docs/design/first-boot.md). What it
// offers depends on where the router runs, which it asks first (`GET /api/v1/system`):
//
// - **Installed**, on the box's own disk: set it up, or restore a configuration file downloaded from a
//   Wrenway router, as after a factory reset or on a new box. "Set up" goes on to the check. "Restore
//   a saved configuration" confirms in place: the page asks for the file and its password (the admin
//   password, once one is saved and this browser is signed in), and the bar turns into Restore and
//   Cancel. On a box that runs from its card (a Raspberry Pi), which is never live, a line in amber
//   says so first when the card couldn't take its /var and its second slot at this boot: nothing is
//   kept after power off, and what to do.
// - **Live, from the install stick** (the stick's first page): "You're running Wrenway from a USB
//   stick.", with Upgrade existing installation first for a compatible disk, then:
//   - **Install on this box**, first, only when a disk can take it (left out entirely when none can:
//     the page offers only what the box can do): it confirms in place, in a danger zone card that
//     names the disk, or lists them to pick one (system/DiskChoice.tsx), and the bar turns into a red
//     "Erase and install" and Cancel. Before the admin password exists it asks for nothing more; once
//     it does, for the admin password. "Bring a saved configuration" adds the file and its password:
//     the installed router then starts from the file, not from what the live one has. Once the
//     router accepts it, the page follows the install to "Remove the USB stick to finish"
//     (system/InstallPage.tsx).
//   - **Try it first** goes on to the check, running from the stick.
//   - **Run from live USB with a saved configuration** restores a file for this session only,
//     confirmed in place as the installed router's restore is.
//   The action bar holds them in that order too, though Try it first moves on: they are the page's
//   choices, read as the lines above them name them.
//
// A restore the router accepts makes it start again on the file, the banner covers the gap, and the
// page signs in with that password and reloads onto the restored router (system/useRestore.tsx). To a
// device on the router's own Wi-Fi, as on a box with one port (#278), a wait that lasts says to turn
// its Wi-Fi off and on, not to replug a cable.
import { useState, type FormEvent } from 'react'
import { write } from '../../api/write'
import { AccountName, PasswordField } from '../../ui/PasswordField'
import { DiskChoice } from '../../system/DiskChoice'
import { install, upgrade, setInstalling, useSystem, type CardProblem, type InstallDisk } from '../../system/install'
import { RESTORE_REFUSALS, useRestore } from '../../system/useRestore'
import { useOnRouterWifi } from '../onePort'
import { StepActions, type StepProps } from '../step'

export function WelcomeStep(props: StepProps) {
  // Nothing until the router has said where it runs, so the page never offers the wrong thing first.
  const system = useSystem()
  if (!system) return null
  return system.live ? <StickWelcome {...props} disks={system.disks} /> : <InstalledWelcome {...props} card={system.card ?? null} />
}

/** What the welcome says when the card the box runs from couldn't take its layout. */
const CARD_PROBLEM: Record<CardProblem, string> = {
  too_small: 'This card is too small: nothing is kept after power off. Write Wrenway to a card of 4 GB or more.',
  failed: "This card couldn't be set up: nothing is kept after power off. Write Wrenway to the card again, or to another one.",
}

/** The password that opens a configuration file here: the admin password once it exists, or the file's own. */
function passwordLabel({ setup }: StepProps) {
  return setup.status.password_saved ? 'Admin password' : "The file's password"
}

function InstalledWelcome({ card, ...props }: StepProps & { card: CardProblem | null }) {
  const onWifi = useOnRouterWifi()
  const [restoring, setRestoring] = useState(false)
  const restore = useRestore({ path: '/api/v1/system/restore', form: 'restore', passwordLabel: passwordLabel(props), action: 'Restore', onWifi })

  return (
    <div className="py-3">
      {card && <p className="mb-3 font-medium text-amber-800">{CARD_PROBLEM[card]}</p>}
      <p className="text-slate-700">Set your router up step by step, or restore a configuration you downloaded from a Wrenway router: it comes back as it was then.</p>
      {restoring && <div className="mt-6">{restore.fields}</div>}
      <StepActions
        actions={
          restoring
            ? [{ label: restore.label, primary: true, disabled: !restore.ready, pending: restore.pending, form: 'restore' }, { label: 'Cancel', local: true, onClick: () => setRestoring(false) }]
            : [
                { label: 'Set up', primary: true, leaves: true, onClick: props.next },
                { label: 'Restore a saved configuration', local: true, onClick: () => setRestoring(true) },
              ]
        }
      />
    </div>
  )
}

/** What the stick's first page shows: the choices, or one of them being confirmed. */
type Choosing = 'upgrade' | 'install' | 'restore' | null

function StickWelcome({ disks, ...props }: StepProps & { disks: InstallDisk[] }) {
  const saved = props.setup.status.password_saved
  const [choosing, setChoosing] = useState<Choosing>(null)
  const [chosen, setChosen] = useState<string | null>(null)
  const [bringing, setBringing] = useState(false)
  const [password, setPassword] = useState('')
  const [wrong, setWrong] = useState(false)
  const [busy, setBusy] = useState(false)
  // One disk needs no choice.
  const eligible = disks.filter((d) => d.upgradeable)
  const upgrading = choosing === 'upgrade'
  const targets = upgrading ? eligible : disks
  const disk = targets.length === 1 ? targets[0] : targets.find((d) => d.id === chosen)
  const onWifi = useOnRouterWifi()

  const restore = useRestore({ path: '/api/v1/system/restore', form: 'restore', passwordLabel: passwordLabel(props), action: 'Restore', onWifi })
  const brought = useRestore({
    path: '/api/v1/system/restore',
    form: 'install-brought',
    passwordLabel: passwordLabel(props),
    action: 'Erase and install',
    send: async (request, opens) => {
      if (!disk) return undefined
      const { data, refusal } = await write(install(disk.id, '', request), RESTORE_REFUSALS)
      if (data) setInstalling({ job: data.id, disk: disk.name, signIn: opens })
      return refusal
    },
  })

  const cancel = () => {
    setChoosing(null)
    setChosen(null)
    setBringing(false)
    setPassword('')
    setWrong(false)
  }

  const submit = async (event: FormEvent) => {
    event.preventDefault()
    if (!disk || (saved && !password) || busy) return
    setBusy(true)
    try {
      // Every refusal shows over the screen; a wrong password outlines its field red as well.
      const { data, refusal } = await write(upgrading ? upgrade(disk.id, password) : install(disk.id, password))
      if (data) return setInstalling({ job: data.id, disk: disk.name, upgrading })
      if (refusal?.code === 'wrong_password') setWrong(true)
    } finally {
      setBusy(false)
    }
  }

  if (choosing === 'install' || upgrading) {
    let label = 'Erase and install'
    if (!disk) label = 'Erase and install · choose a disk'
    else if (bringing) label = brought.label
    else if (saved && !password) label = 'Erase and install · needs the password'
    if (upgrading) label = disk ? 'Upgrade Wrenway' : 'Upgrade · choose a disk'
    const ready = !!disk && (bringing ? brought.ready : !saved || !!password)
    return (
      <div className="py-3">
        <section aria-label={upgrading ? 'Upgrade' : 'Danger zone'} className={upgrading ? 'rounded-2xl bg-white p-4 shadow-sm' : 'rounded-2xl bg-white p-4 shadow-sm ring-2 ring-red-500'}>
          {upgrading ? (
            <p className="mb-3">Your settings stay on the disk. If the new version fails its startup checks, the router restarts with the previous version.</p>
          ) : <h2 className="mb-3 text-xs font-bold tracking-wide text-red-700 uppercase">Danger zone</h2>}
          <DiskChoice upgrading={upgrading} disks={targets} chosen={chosen} onChoose={setChosen} />
          {bringing ? (
            <div className="mt-4">{brought.fields}</div>
          ) : (
            <form id="install" onSubmit={submit} aria-label={upgrading ? 'Upgrade existing installation' : 'Install on this box'} className="mt-4">
              {saved && (
                <>
                  <AccountName />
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
                </>
              )}
              {!upgrading && <button type="button" onClick={() => setBringing(true)} className="mt-2 min-h-11 w-full rounded-xl font-semibold text-blue-600 active:bg-blue-50">
                Bring a saved configuration
              </button>}
            </form>
          )}
        </section>
        <StepActions
          actions={[
            { label, primary: true, tone: upgrading ? undefined : 'danger', disabled: !ready, pending: bringing ? brought.pending : busy, form: bringing ? 'install-brought' : 'install' },
            { label: 'Cancel', local: true, onClick: cancel },
          ]}
        />
      </div>
    )
  }

  if (choosing === 'restore') {
    return (
      <div className="py-3">
        <p className="text-slate-700">For this session only: the router runs from the stick as the file has it, until you power off.</p>
        <div className="mt-6">{restore.fields}</div>
        <StepActions
          actions={[
            { label: restore.label, primary: true, disabled: !restore.ready, pending: restore.pending, form: 'restore' },
            { label: 'Cancel', local: true, onClick: cancel },
          ]}
        />
      </div>
    )
  }

  const installable = disks.length > 0
  return (
    <div className="py-3">
      <p className="text-slate-700">You're running Wrenway from a USB stick.</p>
      <dl className="mt-6 flex flex-col gap-5">
        {eligible.length > 0 && (
          <div>
            <dt className="font-semibold">Upgrade existing installation</dt>
            <dd className="mt-1 text-slate-700">Use the version on this stick and keep your router’s settings.</dd>
          </div>
        )}
        {installable && (
          <div>
            <dt className="font-semibold">Install on this box</dt>
            <dd className="mt-1 text-slate-700">Erases {disks.length === 1 ? disks[0].name : 'the disk you choose'} and installs Wrenway on it.</dd>
          </div>
        )}
        <div>
          <dt className="font-semibold">Try it first</dt>
          <dd className="mt-1 text-slate-700">Runs from the stick without changing anything on this box. You can install it later, with what you set up.</dd>
        </div>
        <div>
          <dt className="font-semibold">Run from live USB with a saved configuration</dt>
          <dd className="mt-1 text-slate-700">Runs from the stick with a configuration you saved earlier, until you power off.</dd>
        </div>
      </dl>
      <StepActions
        actions={[
          ...(eligible.length ? [{ label: 'Upgrade existing installation', primary: true, local: true, onClick: () => setChoosing('upgrade') }] : []),
          ...(installable ? [{ label: 'Install on this box', primary: !eligible.length, local: true, onClick: () => setChoosing('install') }] : []),
          // Not marked as leaving, so the bar keeps the order of the lines.
          { label: 'Try it first', primary: !installable, onClick: props.next },
          { label: 'Run from live USB with a saved configuration', local: true, onClick: () => setChoosing('restore') },
        ]}
      />
    </div>
  )
}
