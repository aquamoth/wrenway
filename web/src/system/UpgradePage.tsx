// The page while the router upgrades itself (docs/design/upgrades.md, #315): a full page of its own,
// in place of the daily view, under the connection banner, on every signed-in page, whichever one
// started it, so nobody changes the router meanwhile. It follows the upgrade's job live (the `jobs`
// topic):
//
// - **Writing**: "Upgrading to 1.2.0", the percent written and read back, and Cancel, which stops the
//   writing, and the fetching of a release before it (`DELETE /api/v1/system/firmware/upgrade`): the job ends cancelled, and the daily view is
//   back as it was.
// - **Restarting**: once it is written whole the box restarts into it, on trial. The page says
//   "Restarting…" and, on a router with a Wi-Fi, to join that Wi-Fi again should the device leave it
//   meanwhile; once the router answers again it loads afresh onto Home (as after Restart).
// - **Failed**: "1.2.0 couldn't be written", why, and Back, to the daily view.
import { useState } from 'react'
import { api, type Job } from '../api/client'
import { useLive } from '../api/live'
import { write } from '../api/write'
import { useLoadHomeOnceBack } from '../pages/settings/SettingsSheets'
import { ActionBar } from '../ui/ActionBar'
import { Spinner } from '../ui/Spinner'

export type Upgrade =
  | { kind: 'writing'; version: string; percent: number }
  | { kind: 'restarting'; version: string }
  | { kind: 'failed'; version: string; error: string; back: () => void }

const upgrading = (job: Job) => job.status.kind === 'upgrade' && job.status.state === 'running'

/**
 * The upgrade this page follows: one the router writes now, then its end. Restarting stays so until
 * the page loads afresh: the router back from the restart no longer has the job. A cancelled one is
 * over at once, and a failed one once the owner taps Back.
 */
export function useUpgrade(): Upgrade | null {
  const jobs = useLive('jobs')
  const [followed, setFollowed] = useState<{ id: string; version: string } | null>(null)
  const [restarting, setRestarting] = useState(false)
  const running = jobs?.find(upgrading)
  if (running && running.id !== followed?.id && !restarting) setFollowed({ id: running.id, version: running.status.version ?? '' })
  const job = followed ? jobs?.find((j) => j.id === followed.id) : undefined
  const state = job?.status.state
  if (state === 'done' && !restarting) setRestarting(true)
  // Cancelled, or gone from a router that answers without it (its core started again).
  if (followed && !restarting && jobs && (!job || state === 'cancelled')) setFollowed(null)

  if (!followed) return null
  if (restarting) return { kind: 'restarting', version: followed.version }
  if (!job) return null
  if (state === 'failed') return { kind: 'failed', version: followed.version, error: job.status.error ?? '', back: () => setFollowed(null) }
  return { kind: 'writing', version: followed.version, percent: job.status.progress.done }
}

export function UpgradePage({ upgrade }: { upgrade: Upgrade }) {
  const heading =
    upgrade.kind === 'restarting' ? 'Restarting…' : upgrade.kind === 'failed' ? `${upgrade.version} couldn't be written` : `Upgrading to ${upgrade.version}`
  return (
    <div className="pt-safe">
      <main className="mx-auto flex min-h-dvh w-full max-w-md flex-col px-5 pt-6">
        {/* As far down as the sign-in page's title. */}
        <h1 className="mt-17 text-center text-3xl font-bold break-words">{heading}</h1>
        {upgrade.kind === 'writing' && <Writing percent={upgrade.percent} />}
        {upgrade.kind === 'restarting' && <Restarting />}
        {upgrade.kind === 'failed' && (
          <>
            <p className="mt-8 break-words text-slate-600">{upgrade.error}</p>
            <p className="mt-4 text-slate-600">The router runs on as it was. You can try again.</p>
            <div className="mt-auto pb-6">
              <ActionBar actions={[{ label: 'Back', primary: true, local: true, onClick: upgrade.back }]} />
            </div>
          </>
        )}
      </main>
    </div>
  )
}

function Writing({ percent }: { percent: number }) {
  // Cancelled, the page goes once the job says so; refused, Cancel is offered again.
  const [cancelling, setCancelling] = useState(false)
  const cancel = async () => {
    setCancelling(true)
    const { refusal } = await write(api.DELETE('/api/v1/system/firmware/upgrade'))
    if (refusal) setCancelling(false)
  }
  return (
    <>
      <div
        role="progressbar"
        aria-label="Written"
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={percent}
        className="mt-10 h-3 w-full overflow-hidden rounded-full bg-slate-200"
      >
        <div className="h-full rounded-full bg-blue-600 transition-[width] motion-reduce:transition-none" style={{ width: `${percent}%` }} />
      </div>
      <p className="mt-2 text-center text-lg font-semibold">{percent}%</p>
      <p className="mt-8 text-slate-600">Leave the router and any USB stick as they are until it restarts.</p>
      <div className="mt-auto pb-6">
        <ActionBar actions={[{ label: cancelling ? 'Cancelling…' : 'Cancel', pending: cancelling, onClick: cancel }]} />
      </div>
    </>
  )
}

function Restarting() {
  useLoadHomeOnceBack(true)
  const wifi = useLive('wifi')?.[0]?.spec.name
  return (
    <>
      <div className="mt-8 text-center text-3xl text-slate-400">
        <Spinner />
      </div>
      <p className="mt-8 text-slate-600">This page goes on by itself once the router answers.</p>
      {wifi && <p className="mt-4 text-slate-600">If this device leaves the Wi-Fi {wifi}, join it again.</p>}
    </>
  )
}
