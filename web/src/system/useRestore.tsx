// Restoring a configuration file, wherever it is offered (docs/design/first-boot.md: The configuration
// file): the Settings tab's danger zone, the first page of a router at first boot, and the sign-in
// page during the recovery; and the stick's first page, for an install that brings a file, which it
// sends its own way (`send`). Each puts the fields where it shows them and the primary button in its
// own action bar; this hook keeps what they share:
//
// - the file, chosen with a control that then names it, in a dialog that shows only .age files where the
//   browser can filter on them (phones show every file);
// - a password: the admin password once it exists (signed in), otherwise the file's own;
// - the file's own password too, signed in, only once the appliance said the admin password doesn't
//   open the file (`file_password_needed`);
// - a file from another box: the appliance says so before anything changes (`another_box`), the
//   form shows its words, and the primary button restores it all the same;
// - how much of the file is restored, once it is chosen: everything in it, or its settings alone
//   (HowMuch.tsx).
//
// A wrong password outlines its field red and says so over the screen, in the appliance's words
// ("Incorrect admin password." or "Incorrect file password."); a file that isn't one, or is from a
// newer Wrenway, outlines the file's control red and says why over the screen. Once accepted, the
// button stays pending ("Restoring…" with a spinner), and the page signs in and loads afresh onto the
// Home tab, once the router is back when it starts again on the file (system/configuration.ts). Should
// the router not answer within 15 seconds, one line appears under the fields, and nothing else moves:
// "If this page doesn't continue, unplug this device's network cable and plug it back in." (#132), or,
// to a device on the router's own Wi-Fi (`onWifi`), "If this page doesn't continue, turn this device's
// Wi-Fi off and on." (#278)
import { useEffect, useId, useState, type FormEvent, type ReactNode } from 'react'
import { write, type Refusal, type WriteOptions } from '../api/write'
import { cx } from '../ui/cx'
import { AccountName, PasswordField } from '../ui/PasswordField'
import { HowMuch } from './HowMuch'
import { restore, revertNoticeAt, signInOnceBack, type RestorePath, type RestoreRequest } from './configuration'

/** How long the page waits for the router after a restore before it says what may help, in milliseconds. */
const REPLUG_AFTER = 15_000

/**
 * What may help when the router doesn't answer after a restore: a device behind a switch, or one that
 * missed the router dropping its LAN ports, keeps its old address on a restored LAN subnet until its
 * link goes down and up.
 */
const REPLUG = "If this page doesn't continue, unplug this device's network cable and plug it back in."

/** The same, for a device on the router's own Wi-Fi, which has no cable to unplug. */
const REJOIN = "If this page doesn't continue, turn this device's Wi-Fi off and on."

/**
 * How a restore, or an install that brings a file, reports its refusals (api/write.ts): the form
 * itself says that the file needs its own password too, and that it is from another box; every other
 * refusal goes to the notification bar, a wrong password or file as well as outlined red here.
 */
export const RESTORE_REFUSALS: WriteOptions = { report: (refusal) => refusal.code !== 'file_password_needed' && refusal.code !== 'another_box' }

export type Restore = {
  /** The fields, in a form with the id `form`, which the primary button submits. */
  fields: ReactNode
  /** The primary button's label, from `action`: what it still needs, if anything. */
  label: string
  ready: boolean
  pending: boolean
}

export function useRestore({ path, form, passwordLabel, action, send, onWifi = false }: {
  path: RestorePath
  /** Whether this device is on the router's own Wi-Fi, as far as the page can tell: it has no cable. */
  onWifi?: boolean
  /**
   * Sends the file another way than as a restore to `path`, as an install that brings it does,
   * reporting refusals as `RESTORE_REFUSALS` says: it answers the appliance's refusal, if any, and
   * takes it from there once accepted, with the password that opened the file.
   */
  send?: (request: RestoreRequest, opens: string) => Promise<Refusal | undefined>
  form: string
  /** "Admin password", or "The file's password" where there is no admin password to type. */
  passwordLabel: string
  /** What the primary button does: "Restore", or "Erase and install" for an install that brings the file. */
  action: string
}): Restore {
  const [file, setFile] = useState<File | null>(null)
  const [password, setPassword] = useState('')
  const [filePassword, setFilePassword] = useState('')
  const [askFilePassword, setAskFilePassword] = useState(false)
  const [anotherBox, setAnotherBox] = useState<string | null>(null)
  const [wrong, setWrong] = useState<'password' | 'file-password' | 'file' | null>(null)
  const [everything, setEverything] = useState(true)
  const [pending, setPending] = useState(false)
  // Accepted: the page waits for the router, and after `REPLUG_AFTER` says what may help.
  const [waiting, setWaiting] = useState(false)
  const [replug, setReplug] = useState(false)
  const fileId = useId()

  useEffect(() => {
    if (!waiting) return
    const t = setTimeout(() => setReplug(true), REPLUG_AFTER)
    return () => clearTimeout(t)
  }, [waiting])

  const submit = async (event: FormEvent) => {
    event.preventDefault()
    if (!file || !password || (askFilePassword && !filePassword) || pending) return
    setPending(true)
    const request = { file, password, filePassword: askFilePassword ? filePassword : undefined, anotherBox: anotherBox !== null, settingsOnly: !everything }
    // The router's admin password is the one that opened the file from now on.
    const opens = askFilePassword ? filePassword : password
    let refusal: Refusal | undefined
    if (send) {
      refusal = await send(request, opens)
      if (!refusal) return
    } else {
      const noticeBefore = await revertNoticeAt()
      const sent = await write(restore(path, request), RESTORE_REFUSALS)
      if (!sent.refusal) {
        setWaiting(true)
        await signInOnceBack(opens, sent.response.status === 202, noticeBefore)
        return
      }
      refusal = sent.refusal
    }
    setPending(false)
    // The words are in the notification bar already (RESTORE_REFUSALS); the form shows where it is wrong.
    switch (refusal.code) {
      case 'wrong_password':
        return setWrong('password')
      case 'wrong_file_password':
        return setWrong('file-password')
      case 'file_password_needed':
        return setAskFilePassword(true)
      case 'another_box':
        return setAnotherBox(refusal.message)
      case 'not_a_configuration':
      case 'too_new':
        return setWrong('file')
    }
  }

  let label = action
  if (!file) label = `${action} · needs the file`
  else if (!password) label = `${action} · needs the password`
  else if (askFilePassword && !filePassword) label = `${action} · needs the file's password`
  else if (anotherBox) label = `${action} anyway`
  const ready = !!file && !!password && (!askFilePassword || !!filePassword)

  const fields = (
    <form id={form} onSubmit={submit} className="flex flex-col gap-3">
      <AccountName />
      <label
        htmlFor={fileId}
        className={cx(
          'flex min-h-14 cursor-pointer items-center gap-3 rounded-xl bg-white px-3 shadow-sm ring-2 focus-within:ring-blue-500',
          wrong === 'file' ? 'ring-red-500' : 'ring-transparent',
        )}
      >
        <span className="text-2xl" aria-hidden="true">📄</span>
        <span className={cx('min-w-0 flex-1 truncate', file ? 'font-semibold' : 'text-slate-400')}>{file ? file.name : 'Choose the configuration file'}</span>
        <input
          id={fileId}
          type="file"
          accept=".age"
          aria-label="Configuration file"
          aria-invalid={wrong === 'file'}
          className="sr-only"
          onChange={(e) => {
            setFile(e.target.files?.[0] ?? null)
            setWrong(null)
            setAnotherBox(null)
            setAskFilePassword(false)
          }}
        />
      </label>
      {file && (
        <HowMuch
          label="What to restore"
          everything={everything}
          onChange={(everything) => {
            setEverything(everything)
            // What the appliance says of another box depends on it.
            setAnotherBox(null)
          }}
          says={everything ? 'All the file holds.' : 'Not its traffic history, floor plans or plugin sign-ins.'}
        />
      )}
      <PasswordField
        label={passwordLabel}
        placeholder={passwordLabel}
        value={password}
        onChange={(value) => {
          setPassword(value)
          setWrong(null)
        }}
        autoComplete="current-password"
        invalid={wrong === 'password'}
      />
      {askFilePassword && (
        <PasswordField
          label="The file's password"
          placeholder="The file's password: the admin password it was downloaded with"
          value={filePassword}
          onChange={(value) => {
            setFilePassword(value)
            setWrong(null)
          }}
          autoComplete="current-password"
          invalid={wrong === 'file-password'}
        />
      )}
      {anotherBox && <p className="font-semibold text-amber-800">{anotherBox}</p>}
      {replug && <p className="px-1 text-slate-700">{onWifi ? REJOIN : REPLUG}</p>}
    </form>
  )
  return { fields, label: pending ? 'Restoring…' : label, ready, pending }
}
