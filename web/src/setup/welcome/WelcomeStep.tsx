// The first page of a router at first boot, after the doorway (docs/design/first-boot.md): set it
// up, or restore a configuration file downloaded from a Wrenway router, as after a factory reset or on
// a new box. "Set up" goes on to the check. "Restore a saved configuration" confirms in place: the
// page asks for the file and its password (the admin password, once one is saved and this browser is
// signed in), and the bar turns into Restore and Cancel. Once the router accepts it, it starts again
// on the file, the banner covers the gap, and the page signs in with that password and reloads onto
// the restored router (system/useRestore.tsx).
import { useState } from 'react'
import { useRestore } from '../../system/useRestore'
import { StepActions, type StepProps } from '../step'

export function WelcomeStep({ setup, next }: StepProps) {
  const [restoring, setRestoring] = useState(false)
  const restore = useRestore({
    path: '/api/v1/system/restore',
    form: 'restore',
    passwordLabel: setup.status.password_saved ? 'Admin password' : "The file's password",
    action: 'Restore',
  })

  return (
    <div className="py-3">
      <p className="text-slate-700">Set your router up step by step, or restore a configuration you downloaded from a Wrenway router: it comes back as it was then.</p>
      {restoring && <div className="mt-6">{restore.fields}</div>}
      <StepActions
        actions={
          restoring
            ? [{ label: restore.label, primary: true, disabled: !restore.ready, pending: restore.pending, form: 'restore' }, { label: 'Cancel', local: true, onClick: () => setRestoring(false) }]
            : [
                { label: 'Set up', primary: true, leaves: true, onClick: next },
                { label: 'Restore a saved configuration', local: true, onClick: () => setRestoring(true) },
              ]
        }
      />
    </div>
  )
}
