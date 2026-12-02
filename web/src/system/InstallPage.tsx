// The page while the router installs itself onto the box's disk, from the install stick: a full page
// of its own, in place of the daily view or the wizard, under the connection banner. It follows the
// install's job live (the `jobs` topic) through its phases: erasing the disk, copying Wrenway onto it,
// finishing. Then it says the one thing left to do: "Remove the USB stick to finish". The box restarts
// from its disk once the stick is out, so the page loses the router and the banner covers the gap.
// The page goes on (`onOver`) once the router is back from its disk, a new router whose jobs don't
// hold this one. An install that brought a configuration file comes back as that file's router, which
// never had this page's session: once the page has lost the live router, it signs in with the file's
// password and reloads (system/configuration.ts). A failed install says why, and Back returns to the
// router, which goes on running from the stick.
import { useEffect, useRef, useState } from 'react'
import { useLive, useReachable } from '../api/live'
import { ActionBar } from '../ui/ActionBar'
import { Spinner } from '../ui/Spinner'
import { signInOnceInstalled } from './configuration'
import { setInstalling, type Installing } from './install'

const PHASES = [
  { phase: 'erasing', label: 'Erasing the disk' },
  { phase: 'copying', label: 'Copying Wrenway onto it' },
  { phase: 'finishing', label: 'Putting your setup on it' },
] as const

export function InstallPage({ installing, onOver }: { installing: Installing; onOver: () => void }) {
  const jobs = useLive('jobs')
  const reachable = useReachable()
  const job = jobs?.find((j) => j.id === installing.job)
  const phase = job?.status.phase ?? null
  // The phase is kept once reached: a new router, back from its disk, no longer has the job.
  const [reachedStick, setReachedStick] = useState(false)
  const ready = reachedStick || phase === 'remove_stick'
  useEffect(() => {
    if (phase === 'remove_stick') setReachedStick(true)
  }, [phase])

  // Over once the router is back from its disk: a new router, which never ran this install. The live
  // router's job is done as the box restarts, and the live router goes with it (in the simulator, its
  // core starts again on what the install carried).
  const over = jobs !== undefined && !job && ready
  const signIn = installing.signIn
  const signingIn = useRef(false)
  useEffect(() => {
    if (signIn) {
      if (!ready || reachable || signingIn.current) return
      signingIn.current = true
      void signInOnceInstalled(signIn)
    } else if (over) {
      setInstalling(null)
      onOver()
    }
  }, [over, ready, reachable, signIn, onOver])

  const failed = job?.status.state === 'failed'
  const reached = PHASES.findIndex((p) => p.phase === phase)
  const heading = failed ? 'The install failed' : ready ? 'Remove the USB stick to finish' : 'Installing Wrenway'

  return (
    <div className="pt-safe">
      <main className="mx-auto flex min-h-dvh w-full max-w-md flex-col px-5 pt-6">
        {/* As far down as the sign-in page's title. */}
        <h1 className="mt-17 text-center text-3xl font-bold">{heading}</h1>
        {failed ? (
          <>
            <p className="mt-8 text-slate-600">{job?.status.error}</p>
            <p className="mt-4 text-slate-600">The router goes on running from the USB stick, as it was. You can try again.</p>
            <div className="mt-auto pb-6">
              <ActionBar actions={[{ label: 'Back', primary: true, local: true, onClick: () => setInstalling(null) }]} />
            </div>
          </>
        ) : ready ? (
          <>
            <p className="mt-8 text-slate-600">Wrenway is installed on {installing.disk}, with {signIn ? 'your saved configuration' : 'your setup'}.</p>
            <p className="mt-4 text-slate-600">
              Pull the USB stick out of the router. It restarts from its disk by itself, {signIn ? 'as the file has it' : 'as it is now'}, and this page reconnects.
            </p>
          </>
        ) : (
          <>
            <p className="mt-8 text-slate-600">On {installing.disk}. Leave the router and its USB stick as they are until it is done.</p>
            <ol aria-label="Install" className="mt-6 flex flex-col gap-3">
              {PHASES.map((p, i) => {
                const done = i < reached
                const now = i === reached || (reached < 0 && i === 0)
                return (
                  <li key={p.phase} aria-current={now ? 'step' : undefined} className={now || done ? 'font-semibold' : 'text-slate-400'}>
                    <span className="inline-block w-7" aria-hidden="true">
                      {done ? '✅' : now ? <Spinner /> : '·'}
                    </span>
                    {p.label}
                  </li>
                )
              })}
            </ol>
          </>
        )}
      </main>
    </div>
  )
}
