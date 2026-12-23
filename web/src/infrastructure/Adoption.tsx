// Adoption on a switch's or access point's sheet (#205), the content of its Adoption tab
// (SetupTabs): the router sets a factory-fresh device up itself, rather than the owner by hand.
// Only for a trusted device reached by cable, of a model the router adopts. The core supplies the
// state, steps and any warning.
//
// - **Offered** shows Adopt (or Adopt anyway after a warning for an untested model or firmware),
//   after a field for the password on its label when the model asks for it
//   (`adoption.asks_label_password`): used once, to sign in. A failed attempt can add its recovery
//   password.
// - **Try again** (#258), in place of Adopt beside a failure the router can pick up from
//   (`adoption.retry`): it signs in with the password it set and goes on from where it failed. The
//   label field stays, sent only when filled in. A wait that timed out adds what the router last
//   saw of it (`adoption.last_seen`).
// - **Adopting**: a ring of how far it is, as its job goes (`useLive('jobs')`); the current step
//   label comes from the job (`status.step_label` / `status.steps`) and shows on hover or tap.
// - **Adopted**: "Adopted ✓", the user its own settings page takes (`adoption.user`), Wi-Fi status
//   for access points, a switch's ports while the router sets them (portsLine.ts, #259), and the
//   admin password the router gave it, masked until asked.
// - **Failed**: what failed and what to do, in the router's words, and Try again where it can.
// - **Needs a factory reset**: one warning line.
// - **Placing** and **after another** (#221): the router's one line, in place of Adopt.
// - While the router adopts another device (#354), one at a time: Adopt or Try again is grayed out,
//   after the router's line of what to wait for (`adoption.waits`).
import { RadioStatus } from '../wifi/RadioStatus'
import { portsLine } from './portsLine'
import { useState } from 'react'
import type { Infrastructure, Job, Schemas } from '../api/client'
import { api } from '../api/client'
import { useLive } from '../api/live'
import { write } from '../api/write'
import { cx } from '../ui/cx'
import { CopyButton } from '../ui/CopyButton'
import { Eye, PasswordField } from '../ui/PasswordField'
import { blocked, useSend } from '../ui/send'
import { Spinner } from '../ui/Spinner'

/** The Adoption tab's content, or nothing for a device the router can't adopt. */
export function Adoption({ item }: { item: Infrastructure }) {
  const adoption = item.status.adoption
  const jobs = useLive('jobs')
  const { hint, pending, send } = useSend()
  const [label, setLabel] = useState('')
  if (!adoption) return null
  const job = jobs?.find((j) => j.id === adoption.job)
  const untested = adoption.untested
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
  const why = hint ?? adoption.waits ?? undefined
  const lastSeen = adoption.last_seen && <p className="mt-2 text-sm text-slate-600">{adoption.last_seen}</p>
  const go = (
    <>
      {adoption.waits && <p className="mb-3 text-sm text-slate-600">{adoption.waits}</p>}
      {adoption.asks_label_password && (
        <div className="mb-3">
          <PasswordField label="Password on its label" placeholder="Password on its label" value={label} onChange={setLabel} autoComplete="off" />
        </div>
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
    </>
  )
  const recovery = adoption.recovery_password_available && (
    <div className="my-3">
      <p className="text-sm text-slate-600">Sign in to it with this password, or with its factory one.</p>
      <AdminPassword id={item.id} />
    </div>
  )

  switch (adoption.state) {
    case 'offered':
      return (
        <>
          {untested && <p className="mb-3 font-medium text-amber-800">⚠ {untested.warning}</p>}
          {adoption.why && <p className="mb-3 text-sm text-amber-900">{adoption.why}</p>}
          {adoption.last_seen && <p className="mb-3 text-sm text-slate-600">{adoption.last_seen}</p>}
          {recovery}
          {go}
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
          {adoption.ports && <PortsStatus ports={adoption.ports} />}
          <p className="mt-2 text-slate-600">
            {adoption.guarded_uplink
              ? `Only port ${adoption.guarded_uplink} accepts DHCP replies and IPv6 router advertisements.`
              : adoption.guard_unavailable
                ? 'Wrenway can’t block other DHCP servers or IPv6 router advertisements on this device. Clients may receive them.'
                : 'Protection against other DHCP servers and IPv6 router advertisements is unverified.' }
          </p>
          <AdminPassword id={item.id} />
        </>
      )
    case 'failed':
      return (
        <>
          <p className="font-bold text-orange-700">Adoption failed</p>
          <p className="mt-2 text-slate-600">{adoption.why}</p>
          {lastSeen}
          {recovery}
          {adoption.retry && <div className="mt-3">{go}</div>}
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

/** An adopted switch's ports, while the router sets them or once that failed. */
function PortsStatus({ ports }: { ports: Schemas['PortsStatus'] }) {
  const line = portsLine(ports)
  if (!line) return null
  return (
    <p role="status" className={cx('text-sm', line.tone === 'failed' ? 'text-orange-800' : 'text-slate-600')}>
      {line.tone === 'updating' && <Spinner className="mr-2" />}
      {line.text}
    </p>
  )
}

/** The ring's radius and length, in its 56-unit square. */
const RADIUS = 22
const LENGTH = 2 * Math.PI * RADIUS

/** How far an adoption is, as a ring; the step under way shows on hover, or once it is tapped. */
function Progress({ job }: { job?: Job }) {
  const steps = job?.status.steps ?? []
  const total = Math.max(job?.status.progress.total ?? steps.length, 1)
  const done = Math.min(job?.status.progress.done ?? 0, total)
  const step = job?.status.step_label ?? steps[Math.min(done, Math.max(steps.length - 1, 0))]?.label ?? 'Adopting'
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
 * The admin password the router gave the device, masked: the eye shows it and the copy icon copies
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
