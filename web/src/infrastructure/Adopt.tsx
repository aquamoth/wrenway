// Adoption (#205) at the foot of a switch's or an access point's sheet: the router sets a
// factory-fresh device up itself, rather than the owner by hand. The core supplies the state, the
// steps and any warning. What the owner needs to know before the tap stands right above the button.
//
// - **Adopt**, or Adopt anyway after a warning for an untested model or firmware, under a field for
//   the password on its label when the model asks for it (`adoption.asks_label_password`): used once,
//   to sign in.
// - **Try again** (#258), in place of Adopt after a failure the router can pick up from
//   (`adoption.retry`): it signs in with the password it set and goes on from where it failed. The
//   label field stays, sent only when filled in. The sheet says what failed.
// - Grayed out, under what to wait for: while the router adopts another device (#354, one at a time,
//   `adoption.waits`), doesn't know yet where it is cabled, or has another to adopt first (#221).
// - **Adopting**, in the button's place: a ring of how far it is, as its job goes
//   (`useLive('jobs')`); the step under way shows on hover or a tap.
import { useState } from 'react'
import type { Infrastructure, Job } from '../api/client'
import { api } from '../api/client'
import { useLive } from '../api/live'
import { write } from '../api/write'
import { cx } from '../ui/cx'
import { PasswordField } from '../ui/PasswordField'
import { ProgressRing } from '../ui/ProgressRing'
import { blocked, useSend } from '../ui/send'
import { Spinner } from '../ui/Spinner'

export function Adopt({ item }: { item: Infrastructure }) {
  const { hint, pending, send } = useSend()
  const [label, setLabel] = useState('')
  const adoption = item.status.adoption
  if (!adoption) return null
  const { untested, state } = adoption
  const waiting = state === 'placing' || state === 'after_another'
  const waits = adoption.waits ?? (waiting ? adoption.why : undefined) ?? undefined
  const why = hint ?? waits
  const adopt = () =>
    write(
      api.POST('/api/v1/infrastructure/{id}/adopt', {
        params: { path: { id: item.id } },
        body: {
          ...(untested ? { confirm_untested: true } : {}),
          ...(adoption.asks_label_password && (label || !adoption.retry) ? { label_password: label } : {}),
        },
      }),
    )
  return (
    <div className="space-y-3 text-sm">
      {state === 'offered' && untested && <p className="font-medium text-amber-800">⚠ {untested.warning}</p>}
      {state === 'offered' && !adoption.retry && adoption.why && <p className="text-amber-900">{adoption.why}</p>}
      {state === 'offered' && !adoption.retry && adoption.last_seen && <p className="text-slate-600">{adoption.last_seen}</p>}
      {waits && (
        <p className="text-slate-600">
          {state === 'placing' && <Spinner className="mr-2" />}
          {waits}
        </p>
      )}
      {adoption.asks_label_password && !waiting && (
        <PasswordField label="Password on its label" placeholder="Password on its label" value={label} onChange={setLabel} autoComplete="off" />
      )}
      <button
        type="button"
        {...blocked(why)}
        aria-busy={pending === 'adopt' || undefined}
        onClick={(e) => {
          e.currentTarget.blur()
          if (!why) send('adopt', adopt)
        }}
        className={cx('min-h-14 w-full rounded-2xl px-2 text-lg font-bold', why ? 'cursor-not-allowed bg-slate-200 text-slate-500' : 'bg-blue-600 text-white active:bg-blue-700')}
      >
        {adoption.retry ? 'Try again' : untested ? 'Adopt anyway' : 'Adopt'}
        {pending === 'adopt' && <Spinner className="ml-2" />}
      </button>
    </div>
  )
}

/** How far `item`'s adoption is, as a ring; the step under way shows on hover, or once it is tapped. */
export function Adopting({ item }: { item: Infrastructure }) {
  return <JobRing label="Adopting" job={item.status.adoption?.job} />
}

/** How far the job `job` of an item is, as a ring called `label`. */
export function JobRing({ label, job: id }: { label: string; job?: string | null }) {
  const job: Job | undefined = useLive('jobs')?.find((j) => j.id === id)
  const steps = job?.status.steps ?? []
  const total = Math.max(job?.status.progress.total ?? steps.length, 1)
  const done = Math.min(job?.status.progress.done ?? 0, total)
  const step = job?.status.step_label ?? steps[Math.min(done, Math.max(steps.length - 1, 0))]?.label ?? label
  return <ProgressRing label={label} done={done} total={total} step={step} />
}
