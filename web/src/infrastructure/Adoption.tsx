// Adoption on a switch's sheet (#205), the content of its Adoption tab (SetupTabs): the router sets a
// factory-fresh switch up itself, rather than the owner by hand. Only for a trusted switch reached by
// cable, of a model the router adopts (a GS1900): `status.adoption` says where it stands. Each state is
// one thing, never an explanation:
//
// - **Offered**: Adopt.
// - **Adopting**: each step, done ✓, under way with a spinner, or still to come, as its job goes
//   (`useLive('jobs')`).
// - **Adopted**: "Adopted ✓", and the admin password the router gave it, with the copy icon: the
//   way into its own settings page from now on. The check that follows turns Check settings into
//   "Settings OK ✓" (TrustBar).
// - **Failed**: what failed and what to do, in the router's words. Nothing was saved on the switch.
// - **Needs a factory reset**: one warning line, "Factory reset the switch to enable adoption."
// - **Untested firmware**: the router's one line.
import type { Infrastructure, Job, Schemas } from '../api/client'
import { api } from '../api/client'
import { useLive } from '../api/live'
import { write } from '../api/write'
import { cx } from '../ui/cx'
import { CopyButton } from '../ui/CopyButton'
import { blocked, useSend } from '../ui/send'
import { Spinner } from '../ui/Spinner'

type Step = Schemas['AdoptionStep']

/** Each step, in order, as the sheet names it. */
export const STEPS: [Step, string][] = [
  ['way_up', 'Check its way up to the router'],
  ['vlans', 'Make its VLANs'],
  ['ports', 'Set its ports'],
  ['password', 'Set a new admin password'],
  ['snmp', "Set the router's SNMP community"],
  ['management', 'Move its management to the Infrastructure VLAN'],
  ['reached', 'Wait for it on the Infrastructure VLAN'],
  ['save', 'Save its settings'],
]

/** The Adoption tab's content, or nothing for a switch the router can't adopt. */
export function Adoption({ item }: { item: Infrastructure }) {
  const adoption = item.status.adoption
  const jobs = useLive('jobs')
  const { hint, pending, send } = useSend()
  if (!adoption) return null
  const job = jobs?.find((j) => j.id === adoption.job)
  const adopt = () => write(api.POST('/api/v1/infrastructure/{id}/adopt', { params: { path: { id: item.id } } }))

  switch (adoption.state) {
    case 'offered':
      return (
        <button
          type="button"
          {...blocked(hint)}
          aria-busy={pending === 'adopt' || undefined}
          onClick={(e) => {
            e.currentTarget.blur()
            if (!hint) send('adopt', adopt)
          }}
          className={cx('min-h-14 w-full rounded-2xl px-2 text-lg font-bold', hint ? 'cursor-not-allowed bg-slate-200 text-slate-500' : 'bg-blue-600 text-white active:bg-blue-700')}
        >
          Adopt
          {pending === 'adopt' && <Spinner className="ml-2" />}
        </button>
      )
    case 'adopting':
      return (
        <>
          <h3 className="font-bold">Adopting</h3>
          <Progress job={job} />
        </>
      )
    case 'adopted':
      return (
        <>
          <p className="font-bold text-emerald-700">Adopted ✓</p>
          {adoption.admin_password && (
            <div className="mt-2 text-sm text-slate-600">
              Admin password for its settings page:
              <span className="mt-1 flex items-center justify-between gap-3">
                <code className="font-mono text-base break-all text-slate-900 select-all">{adoption.admin_password}</code>
                <CopyButton text={adoption.admin_password} label="Copy admin password" />
              </span>
            </div>
          )}
        </>
      )
    case 'failed':
      return (
        <>
          <p className="font-bold text-orange-700">Adoption failed</p>
          {job && <Progress job={job} />}
          <p className="mt-2 text-slate-600">{adoption.why}</p>
        </>
      )
    case 'needs_factory_reset':
      return <p className="font-medium text-orange-700">⚠ Factory reset the switch to enable adoption.</p>
    default:
      return <p className="text-slate-600">{adoption.why}</p>
  }
}

/** Each step of an adoption, done, under way, failed or still to come. */
function Progress({ job }: { job?: Job }) {
  const done = job?.status.progress.done ?? 0
  const failed = job?.status.state === 'failed'
  return (
    <ol aria-label="Adoption steps" className="mt-2 space-y-1 text-sm">
      {STEPS.map(([step, label], at) => {
        const state = at < done ? 'done' : at === done ? (failed ? 'failed' : 'doing') : 'todo'
        return (
          <li key={step} data-state={state} className={cx('flex items-center gap-2', state === 'todo' && 'text-slate-400', state === 'failed' && 'font-medium text-orange-700')}>
            <span className="w-5 text-center" aria-hidden="true">
              {state === 'done' ? '✓' : state === 'doing' ? <Spinner /> : state === 'failed' ? '✕' : '·'}
            </span>
            {label}
          </li>
        )
      })}
    </ol>
  )
}
