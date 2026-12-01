// Restoring a configuration file without the router's password, from the sign-in page while this
// device is alone with the router soon after it started (docs/design/first-boot.md: Regaining
// access). For an owner who forgot the password and kept a file whose own password they know: it
// brings the router back as it was when the file was downloaded, with that password. The page says
// so, and that everything on the router now is replaced, then asks for the file and its password,
// with a red "Erase and restore" and Back. Once the router accepts it, it starts again on the file,
// and the page signs in with the file's password and reloads (system/useRestore.tsx). A refusal (the
// recovery closed meanwhile) says why over the screen.
import { useRestore } from '../system/useRestore'
import { ActionBar } from '../ui/ActionBar'

export function RestorePage({ onBack }: { onBack: () => void }) {
  const restore = useRestore({ path: '/api/v1/system/recovery/restore', form: 'restore', passwordLabel: "The file's password", action: 'Erase and restore' })
  return (
    <div className="pt-safe">
      <main className="mx-auto flex min-h-dvh w-full max-w-md flex-col px-5 pt-6">
        {/* As far down as the sign-in page's title. */}
        <h1 className="mt-17 text-center text-3xl font-bold">Restore a configuration</h1>
        <div className="mt-8 flex-1 pb-8 text-slate-700">
          <p>Brings the router back as it was when the file was downloaded, with the password it was downloaded with. Everything on the router now is replaced.</p>
          <div className="mt-6">{restore.fields}</div>
        </div>
        <div className="pb-safe sticky bottom-0 -mx-5 bg-slate-100/95 px-5 pt-3 pb-5 backdrop-blur">
          <ActionBar
            actions={[
              { label: restore.label, primary: true, tone: 'danger', disabled: !restore.ready, pending: restore.pending, form: 'restore' },
              { label: 'Back', local: true, leaves: true, onClick: onBack },
            ]}
          />
        </div>
      </main>
    </div>
  )
}
