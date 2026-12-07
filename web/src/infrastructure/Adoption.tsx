// Adoption on a switch's sheet (#205): the router sets a factory-fresh switch up itself, rather than
// the owner by hand. Only for a trusted switch reached by cable, of a model the router adopts (a
// GS1900), at its factory settings and on a firmware adoption was tested with: `status.adoption`
// says which, and why not. The hand-setup steps stay beside it, so the owner may still choose them.
//
// - **Offered**: a line saying what adopting does, and Adopt.
// - **Adopting**: each step, done ✓, under way with a spinner, or still to come, as its job goes
//   (`useLive('jobs')`).
// - **Adopted**: "Adopted ✓", and the admin password the router gave it, with the copy icon: the
//   way into its own settings page from now on. The check that follows turns Check settings into
//   "Settings OK ✓" (TrustBar).
// - **Failed**: what failed and what to do, in the router's words. Nothing was saved on the switch.
// - **Needs a factory reset**: why it isn't at its factory settings, why adoption needs them, and how
//   to reset this model, in its own steps (`factory_reset`), then a check again to have Adopt offered.
// - **Untested firmware**: why not, in a short line.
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

/** The adoption part of a switch's sheet, or nothing for one the router can't adopt. */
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
        <div className="mt-4 rounded-2xl bg-white p-4 shadow-sm">
          <p className="text-slate-600">The router can set up this switch itself: its VLANs, ports, admin password, SNMP and management. It takes about a minute.</p>
          <button
            type="button"
            {...blocked(hint)}
            aria-busy={pending === 'adopt' || undefined}
            onClick={(e) => {
              e.currentTarget.blur()
              if (!hint) send('adopt', adopt)
            }}
            className={cx('mt-3 min-h-14 w-full rounded-2xl px-2 text-lg font-bold', hint ? 'cursor-not-allowed bg-slate-200 text-slate-500' : 'bg-blue-600 text-white active:bg-blue-700')}
          >
            Adopt
            {pending === 'adopt' && <Spinner className="ml-2" />}
          </button>
        </div>
      )
    case 'adopting':
      return (
        <div className="mt-4 rounded-2xl bg-white p-4 shadow-sm">
          <h3 className="font-bold">Adopting</h3>
          <Progress job={job} />
        </div>
      )
    case 'adopted':
      return (
        <div className="mt-4 rounded-2xl bg-white p-4 shadow-sm">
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
        </div>
      )
    case 'failed':
      return (
        <div className="mt-4 rounded-2xl bg-white p-4 shadow-sm ring-2 ring-orange-400 ring-inset">
          <p className="font-bold text-orange-700">Adoption failed</p>
          {job && <Progress job={job} />}
          <p className="mt-2 text-slate-600">{adoption.why}</p>
        </div>
      )
    case 'needs_factory_reset':
      return (
        <div className="mt-4 rounded-2xl bg-white p-4 shadow-sm">
          <h3 className="font-bold">Adopting needs a factory reset</h3>
          <p className="mt-1 text-slate-600">{adoption.why}</p>
          <p className="mt-2 text-sm text-slate-600">The router adopts a switch only at its factory settings, so it never overwrites settings someone made. A factory reset erases all of them.</p>
          {adoption.factory_reset && (
            <>
              <p className="mt-3 text-sm font-bold">To adopt it</p>
              <p className="mt-1 text-sm text-slate-600">{adoption.factory_reset} Then check its settings again, and Adopt shows here.</p>
            </>
          )}
        </div>
      )
    default:
      // Its firmware isn't tested: why not, in a short line.
      return <p className="mt-4 rounded-2xl bg-white p-4 text-sm text-slate-600 shadow-sm">{adoption.why}</p>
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
