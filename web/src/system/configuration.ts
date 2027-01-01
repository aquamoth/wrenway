// The configuration file (docs/design/first-boot.md: The configuration file): downloading it, which
// takes the admin password since the file is encrypted with it, and restoring one. Either is of
// everything or of the settings alone (HowMuch.tsx).
//
// A restore the router accepted is one of two kinds (`POST /system/restore` answers which):
//
// - On a router with History (201), it is a new revision, pending in the confirm window, as a
//   rollback is: the router goes on, with its own certificate and sessions. The page signs in with
//   the password that opened the file (the admin password now) and loads afresh onto the Home tab
//   (#128): the loaded page then confirms it, as every signed-in page confirms a risky change
//   (confirm/confirm.ts). What a file with everything brings beside the settings is put in place then,
//   and the core starts again for it, under the connection banner.
// - On a router without History yet (202), the core starts again on the whole file, without a
//   reboot, with its own certificate still (a file holds none), and keeps it at once: there is no
//   confirm window to open, since the only way back would be the empty first boot (#132). So the page
//   first waits a moment for the old core to stop, then signs in the same way until the new core
//   answers, and loads the Home tab the same way.
//
// While the page waits, should the router revert the restore (a revision nobody confirmed in time,
// as when this device can't reach the router on its new subnet), the page loads afresh as well, so
// the red revert notice shows rather than a spinner that never ends.
import { signIn } from '../api/account'
import { api, fileRequest } from '../api/client'
import { SILENT, write, type Refusal } from '../api/write'
import { loadHome } from '../daily/loadHome'

/** How many bytes a file with everything may come to, for its time limit: the router doesn't say beforehand. */
const EVERYTHING = 250_000_000

/**
 * Downloads the configuration file, as the browser saves a file. Answers the appliance's refusal, if
 * any, which shows in the notification bar too.
 */
export async function download(password: string, everything: boolean): Promise<Refusal | undefined> {
  const { data, refusal, response } = await write(api.POST('/api/v1/system/configuration', { body: { password, everything }, parseAs: 'blob', ...fileRequest(everything ? EVERYTHING : 0) }))
  if (refusal || !data) return refusal
  const disposition = response.headers.get('Content-Disposition') ?? ''
  const name = /filename="([^"]+)"/.exec(disposition)?.[1] ?? 'wrenway-configuration.age'
  const url = URL.createObjectURL(data as Blob)
  const link = document.createElement('a')
  link.href = url
  link.download = name
  link.click()
  setTimeout(() => URL.revokeObjectURL(url), 10_000)
  return undefined
}

/** Where a restore is sent: signed in (or at first boot), or from the recovery, before sign-in. */
export type RestorePath = '/api/v1/system/restore' | '/api/v1/system/recovery/restore'

export type RestoreRequest = { file: File; password: string; filePassword?: string; anotherBox?: boolean; settingsOnly?: boolean }

/** Adds the file and what goes with it to `form`, a restore's or an install's. */
export function bring(form: FormData, { file, password, filePassword, anotherBox, settingsOnly }: RestoreRequest) {
  form.append('file', file)
  form.append('password', password)
  if (filePassword) form.append('file_password', filePassword)
  if (anotherBox) form.append('another_box', 'true')
  if (settingsOnly) form.append('settings_only', 'true')
}

/** Sends a restore, as a form with the file. */
export async function restore(path: RestorePath, request: RestoreRequest) {
  const form = new FormData()
  bring(form, request)
  return api.POST(path, { body: form as never, bodySerializer: (body: unknown) => body as FormData, ...fileRequest(request.file.size) })
}

const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

/**
 * When the revert notice the router shows now was made, by its clock; `null` when there is none, or
 * the page can't read it. Read before a restore, so that the wait after it can tell a newer one.
 */
export async function revertNoticeAt(): Promise<string | null> {
  const { data } = await api.GET('/api/v1/changesets/reverted')
  return data?.status.reverted_at ?? null
}

/**
 * Once a restore was accepted: signs in to the restored router with `password` as soon as it answers,
 * and loads the page afresh onto the Home tab. `restarts` when the core starts again on the restore
 * (202). Should the router revert meanwhile, as when this device never reached it in the confirm
 * window, it says so with a revert notice newer than `noticeBefore` (`revertNoticeAt`): the page
 * then stops waiting and loads afresh too, so the red notice shows. Never resolves.
 */
export async function signInOnceBack(password: string, restarts: boolean, noticeBefore: string | null): Promise<never> {
  // The old core stops a moment after it answered: never sign in to it.
  if (restarts) await wait(1500)
  for (;;) {
    const { response } = await write(signIn(password), SILENT)
    // Signed in, or the router answers but takes another password: either way the page starts again.
    if (response.ok || response.status === 401) break
    const notice = await revertNoticeAt()
    if (notice !== null && notice !== noticeBefore) break
    await wait(1000)
  }
  loadHome()
  return new Promise<never>(() => {})
}

/**
 * Once an install that brought a configuration file is done and the page has lost the live router:
 * signs in to the installed router, back from its disk, with `password`, the file's, as soon as it
 * takes it, and loads the page afresh onto the Home tab. Only a sign-in that works counts: the live
 * router, which never had that password, may still answer a moment. Never resolves.
 */
export async function signInOnceInstalled(password: string): Promise<never> {
  for (;;) {
    await wait(1000)
    const { response } = await write(signIn(password), SILENT)
    if (response.ok) break
  }
  loadHome()
  return new Promise<never>(() => {})
}
