// Adoption on a switch's sheet (#205), the content of its Adoption tab (SetupTabs): the router sets a
// factory-fresh switch up itself, rather than the owner by hand. Only for a trusted switch reached by
// cable, of a model the router adopts. The core supplies the state and any warning.
//
// - **Offered** shows Adopt. A failed attempt can add its recovery instructions.
// - **Adopting**: a ring of how far it is, as its job goes (`useLive('jobs')`); the step under way
//   shows only on hover, or once the ring is tapped.
// - **Adopted**: "Adopted ✓", the user its own settings page takes (`admin` on a GS1900, `root` on
//   OpenWrt: `adoption.user`), and the admin password the router gave it, masked: the eye shows it
//   and the copy icon copies it without showing it, each fetching it only then, so it is in no page
//   until asked (`GET …/admin-password`): the way into its own settings page from now on. The check
//   that follows turns Check settings into "Settings OK ✓" (TrustBar).
// - **Failed**: what failed and what to do, in the router's words. Recovery depends on whether the switch saves each change immediately.
// - **Needs a factory reset**: one warning line, "Factory reset the switch to enable adoption."
// - **Untested firmware**: the router's one line.
// - **Placing** and **after another** (#221): the router's one line, in place of Adopt, while it
//   finds where the switch, or another on its box port, is cabled ("Wait while the router finds
//   where it is cabled."), or while a switch nearer the router is to be adopted first ("Adopt
//   switch-03-01 first."). Switches in a chain are adopted nearest the router first.
import { RadioStatus } from '../wifi/RadioStatus'
import { useState } from 'react'
import type { Infrastructure, Job, Schemas } from '../api/client'
import { api } from '../api/client'
import { useLive } from '../api/live'
import { write } from '../api/write'
import { cx } from '../ui/cx'
import { CopyButton } from '../ui/CopyButton'
import { Eye } from '../ui/PasswordField'
import { blocked, useSend } from '../ui/send'
import { Spinner } from '../ui/Spinner'

type Step = Schemas['AdoptionStep']

/** Each step, in order, as the sheet names it. */
export const STEPS: [Step, string][] = [
  ['way_up', 'Check its way up to the router'],
  ['inspect', 'Check its settings'],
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
  const recovery = adoption.recovery_password_available && (
    <div className="my-3">
      <p className="text-sm text-slate-600">The switch saved this password. You can copy it until Wrenway restarts.</p>
      <AdminPassword id={item.id} />
    </div>
  )

  switch (adoption.state) {
    case 'offered':
      return (
        <>
          {item.spec.kind === 'access_point' && <p className="mb-3 text-orange-800">Use the LAN port and keep the access point powered on. Adoption replaces its router settings. If interrupted, you may need to factory reset it using its reset button.</p>}
          {adoption.why && <p className="mb-3 text-sm text-amber-900">{adoption.why}</p>}
          {recovery}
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
        </>
      )
    case 'adopting':
      return <Progress job={job} />
    case 'adopted':
      return (
        <>
          <p className="font-bold text-emerald-700">Adopted ✓</p>
          {adoption.user && <User user={adoption.user} />}
          {item.spec.kind === 'access_point' && <RadioStatus item={item} />}
          <AdminPassword id={item.id} />
        </>
      )
    case 'failed':
      return (
        <>
          <p className="font-bold text-orange-700">Adoption failed</p>
          <p className="mt-2 text-slate-600">{adoption.why}</p>
          {recovery}
        </>
      )
    case 'needs_factory_reset':
      return <p className="font-medium text-orange-700">⚠ Factory reset the {item.spec.kind === 'access_point' ? 'access point' : 'switch'} to enable adoption.</p>
    case 'placing':
      return (
        <p className="text-slate-600">
          <Spinner className="mr-2" />
          {adoption.why}
        </p>
      )
    case 'after_another':
      return <p className="font-medium text-slate-700">{adoption.why}</p>
    default:
      return <p className="text-slate-600">{adoption.why}</p>
  }
}

/** The ring's radius and length, in its 56-unit square. */
const RADIUS = 22
const LENGTH = 2 * Math.PI * RADIUS

/** How far an adoption is, as a ring; the step under way shows on hover, or once it is tapped. */
function Progress({ job }: { job?: Job }) {
  const total = STEPS.length
  const done = Math.min(job?.status.progress.done ?? 0, total)
  const step = STEPS[Math.min(done, total - 1)][1]
  const percent = Math.round((done / total) * 100)
  return (
    <div className="flex items-center gap-3">
      <div
        role="progressbar"
        aria-label="Adopting"
        aria-valuemin={0}
        aria-valuemax={total}
        aria-valuenow={done}
        aria-valuetext={step}
        tabIndex={0}
        className="group relative size-14 shrink-0 rounded-full outline-none focus-visible:ring-2 focus-visible:ring-blue-500"
      >
        <svg viewBox="0 0 56 56" className="size-14 -rotate-90" aria-hidden="true">
          <circle cx="28" cy="28" r={RADIUS} fill="none" strokeWidth="6" className="stroke-slate-200" />
          <circle
            cx="28"
            cy="28"
            r={RADIUS}
            fill="none"
            strokeWidth="6"
            strokeLinecap="round"
            strokeDasharray={LENGTH}
            strokeDashoffset={LENGTH * (1 - done / total)}
            className="stroke-blue-600 transition-[stroke-dashoffset] duration-500"
          />
        </svg>
        <span className="absolute inset-0 flex items-center justify-center text-xs font-bold text-slate-700" aria-hidden="true">
          {percent}%
        </span>
        <span
          role="tooltip"
          className="pointer-events-none absolute bottom-full left-0 z-10 mb-2 hidden rounded-lg bg-slate-800 px-2 py-1 text-xs whitespace-nowrap text-white group-hover:block group-focus:block"
        >
          {step}
        </span>
      </div>
      <p className="font-bold">Adopting</p>
    </div>
  )
}

/** The user its own settings page takes the admin password as. */
function User({ user }: { user: string }) {
  return (
    <div className="mt-2 flex min-h-10 items-center justify-between gap-2 text-sm text-slate-600">
      User
      <code aria-label="User" className="font-mono text-base text-slate-900">
        {user}
      </code>
    </div>
  )
}

/**
 * The admin password the router gave the switch, masked: the eye shows it and the copy icon copies
 * it without showing it, each fetching it only then, so it is on the page only while shown.
 */
function AdminPassword({ id }: { id: string }) {
  const [shown, setShown] = useState<string>()
  const fetchPassword = async () => {
    const { data } = await write(api.GET('/api/v1/infrastructure/{id}/admin-password', { params: { path: { id } } }))
    return data?.admin_password
  }
  const toggle = async () => setShown(shown === undefined ? await fetchPassword() : undefined)
  return (
    <div className="mt-2 flex items-center justify-between gap-2 text-sm text-slate-600">
      Admin password
      <span className="flex min-w-0 items-center gap-1">
        <code aria-label="Admin password" className={cx('font-mono text-base break-all text-slate-900', shown !== undefined && 'select-all')}>
          {shown ?? '••••••••'}
        </code>
        <button
          type="button"
          aria-label={shown === undefined ? 'Show admin password' : 'Hide admin password'}
          onClick={() => void toggle()}
          className="flex size-10 shrink-0 items-center justify-center rounded-lg text-slate-400 active:bg-slate-100 active:text-slate-600"
        >
          <Eye open={shown === undefined} />
        </button>
        <CopyButton fetchText={fetchPassword} label="Copy admin password" />
      </span>
    </div>
  )
}
