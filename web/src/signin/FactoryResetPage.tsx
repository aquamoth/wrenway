// The factory reset without the password, from the sign-in page while this device is alone with the
// router soon after it started (docs/design/first-boot.md: Regaining access). It is the last resort,
// for an owner who forgot the password, so the page says plainly what is lost, and that signing in
// keeps everything, before the red "Erase and shut down". Back returns to the sign-in page. Once the
// router accepts it, the page shows only that it is erasing everything and shutting down
// (system/ShutDownPage.tsx). A refusal (the recovery closed meanwhile) says why over the screen.
import { api } from '../api/client'
import { shutDown } from '../system/shutDown'
import { ActionBar } from '../ui/ActionBar'
import { refuse, refuseUnreachable } from '../ui/Refusal'

async function erase() {
  const { response, error } = await api.POST('/api/v1/system/recovery/factory-reset')
  if (response.ok) shutDown()
  else if (!refuseUnreachable(error)) refuse(error?.message ?? 'The router refused.')
}

export function FactoryResetPage({ onBack }: { onBack: () => void }) {
  return (
    <div className="pt-safe">
      <main className="mx-auto flex min-h-dvh w-full max-w-md flex-col px-5 pt-6">
        {/* As far down as the sign-in page's title. */}
        <h1 className="mt-17 text-center text-3xl font-bold">Factory reset</h1>
        <div className="mt-8 flex-1 pb-8 text-slate-700">
          <p>Only for a forgotten admin password. If you still know it, go back and sign in: that keeps everything.</p>
          <section aria-label="What is lost" className="mt-6 rounded-2xl bg-white p-4 shadow-sm ring-2 ring-red-500">
            <p>
              A factory reset erases the router's configuration, accounts, sessions, agent grants, certificate, logs and statistics: every device, access group and schedule, and all of History. Only its
              installed version stays.
            </p>
            <p className="mt-3">
              Then it shuts down. When it is turned on again it starts at first boot, as it did when it was new: nothing is routed until it is set up and activated again.
            </p>
          </section>
        </div>
        <div className="pb-safe sticky bottom-0 -mx-5 bg-slate-100/95 px-5 pt-3 pb-5 backdrop-blur">
          <ActionBar
            actions={[
              { label: 'Erase and shut down', primary: true, tone: 'danger', onClick: erase },
              { label: 'Back', local: true, leaves: true, onClick: onBack },
            ]}
          />
        </div>
      </main>
    </div>
  )
}
