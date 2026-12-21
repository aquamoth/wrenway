// The household's Wi-Fi in a bottom sheet, opened from Home: the QR code a
// phone's camera joins with, the Wi-Fi's name, and its password with the copy icon right of it, where
// the browser can copy. Both are shown, since a visitor types what they see. The sheet reads the
// Wi-Fi live, so it and its QR code follow a change.
//
// The owner changes the name and the password where they stand (#162), as first boot's Wi-Fi step
// does, with "New password" for a fresh suggestion from the appliance. A change disconnects every
// Wi-Fi device until it joins again with the new details, so it is confirmed in place
// (docs/design/interaction.md): while a field differs from what is saved, the action bar offers
// Change Wi-Fi and Cancel, under one line that says so, and nothing is saved before Change Wi-Fi.
// Dismissing the sheet drops what wasn't changed. A value the appliance refuses outlines its field
// red, and Change Wi-Fi says what it needs. The change is a revision, which History rolls back.
//
// Everyone uses the same Wi-Fi and the same password: a visitor's device lands in Untrusted until
// someone puts it in a group.
import { useEffect, useId, useMemo, useRef, useState, type ReactNode } from 'react'
import { api, isUnreachable, MAX_WIFI_NAME, MAX_WIFI_PASSWORD, type Schemas } from '../api/client'
import { useLive } from '../api/live'
import { IN_PLACE, write } from '../api/write'
import type { Action } from '../ui/ActionBar'
import { BottomSheet } from '../ui/BottomSheet'
import { CopyButton } from '../ui/CopyButton'
import { cx } from '../ui/cx'
import { useFitText } from '../ui/fitText'
import type { SheetProps } from '../ui/sheets'
import { blocked, useSend } from '../ui/send'
import { Spinner } from '../ui/Spinner'
import { needs, wifiChange, type WifiField } from './change'
import { RadioStatus } from './RadioStatus'
import { qrCode, wifiText } from './wifiCode'

type Spec = Schemas['WifiSpec']
type ByField<T> = Record<WifiField, T>

const NONE: ByField<null> = { name: null, password: null }

export function WifiSheet({ open, onClose }: SheetProps) {
  const wifi = useLive('wifi')?.[0]
  const live = wifi?.spec
  const accessPoints = useLive('infrastructure')?.filter((item) => wifi?.status.access_points.includes(item.id))
  const refused = useLive('anomalies')?.find((a) => a.status.kind === 'wifi_refused')
  // What the appliance answered a change with, until the live Wi-Fi follows, so the confirm step
  // doesn't come back for a moment in between.
  const [answered, setAnswered] = useState<Spec | null>(null)
  useEffect(() => setAnswered(null), [live?.name, live?.password, live?.on_screen])
  // What the owner typed in each field, while it isn't saved; `null` shows what is.
  const [typed, setTyped] = useState<ByField<string | null>>(NONE)
  // What a refused value needs, until its field is typed in again.
  const [needed, setNeeded] = useState<ByField<string | null>>(NONE)
  const { hint, pending, send } = useSend()

  const saved = answered ?? live
  if (!saved) return null
  const fields: Spec = { name: typed.name ?? saved.name, password: typed.password ?? saved.password }
  const change = wifiChange(saved, fields)

  const type = (field: WifiField, value: string) => {
    setTyped((t) => ({ ...t, [field]: value }))
    setNeeded((n) => ({ ...n, [field]: null }))
  }
  const cancel = () => {
    setTyped(NONE)
    setNeeded(NONE)
  }
  const apply = async (spec: Schemas['WifiSpecPatch']) => {
    // Change Wi-Fi says what a refused value needs; the client's words for a request that didn't get
    // through go to the notification bar, since they are not the value's fault.
    const { data, refusal } = await write(api.PATCH('/api/v1/wifi', { body: { spec } }), IN_PLACE)
    if (data) {
      setAnswered(data.spec)
      cancel()
    } else if (refusal && !isUnreachable(refusal)) {
      // The appliance names the field it refused in its code: `invalid_wifi_name`, `invalid_wifi_password`.
      const field: WifiField = refusal.code === 'invalid_wifi_name' ? 'name' : 'password'
      setNeeded((n) => ({ ...n, [field]: needs(field, fields[field]) }))
    }
  }
  // The screen alone: what the owner typed in the fields stays.
  const onScreen = async (on_screen: boolean) => {
    const { data } = await write(api.PATCH('/api/v1/wifi', { body: { spec: { on_screen } } }), IN_PLACE)
    if (data) setAnswered(data.spec)
  }
  const suggest = async () => {
    // A read, but one a tap sends: it says so when it doesn't get through.
    const { data } = await write(api.GET('/api/v1/wifi/suggestion'))
    if (data) type('password', data.password)
  }

  const need = needed.name ?? needed.password
  const actions: Action[] | undefined = change
    ? [
        { label: need ? `Change Wi-Fi · needs ${need}` : 'Change Wi-Fi', primary: true, disabled: need !== null, onClick: () => apply(change) },
        { label: 'Cancel', local: true, onClick: cancel },
      ]
    : undefined

  return (
    <BottomSheet
      open={open}
      onClose={onClose}
      label="Wi-Fi"
      actions={actions}
      bar={change && (
        <p className="text-sm text-slate-700" role="status">
          If your connection uses Wi-Fi, even through an extender, reconnect with the new details. A direct cable can stay connected. Unless a signed-in device reaches Wrenway within 90 seconds, the change reverts.
        </p>
      )}
    >
      <div className="rounded-2xl bg-white p-4 shadow-sm">
        <Code name={saved.name} password={saved.password} />
      </div>
      <div className="mt-3 space-y-2">
        <Field label="Wi-Fi name" value={fields.name} onChange={(v) => type('name', v)} refused={needed.name !== null} maxLength={MAX_WIFI_NAME} />
        <Field
          label="Wi-Fi password"
          value={fields.password}
          onChange={(v) => type('password', v)}
          refused={needed.password !== null}
          maxLength={MAX_WIFI_PASSWORD}
          secret
          // The copy icon copies what is saved, so it is there while the field shows that.
          end={typed.password === null && <CopyButton text={saved.password} label="Copy password" />}
        />
      </div>
      <button
        type="button"
        {...blocked(hint)}
        aria-busy={pending === 'suggest' || undefined}
        onClick={() => send('suggest', suggest)}
        className={cx('mt-1 min-h-10 rounded-lg px-2 text-sm font-semibold text-blue-600', hint ? 'cursor-not-allowed opacity-40' : 'active:bg-blue-50')}
      >
        <span aria-hidden="true">🎲 </span>
        New password
        {pending === 'suggest' && <Spinner className="ml-2" />}
      </button>
      <OnScreen on={saved.on_screen !== false} set={(on) => send('screen', () => onScreen(on))} busy={pending === 'screen'} />
      {accessPoints?.map((item) => (
        <div key={item.id} className="mt-2 rounded-xl bg-white p-3 shadow-sm">
          <p className="font-semibold">{item.spec.name}</p>
          <RadioStatus item={item} builtIn={wifi?.status.built_in} refused={refused} />
        </div>
      ))}
    </BottomSheet>
  )
}

/**
 * A field of the Wi-Fi, as an inline field looks (ui/InlineField.tsx): an input with a visible Edit button in a
 * white card, edited where it stands, outlined red while the appliance refuses its value. It keeps
 * what is typed for the confirm step, rather than saving it. The password is shown, kept exactly as
 * typed, shrunk to fit, and marked for password managers to ignore. Read-only while the router can't
 * be reached.
 */
function Field({ label, value, onChange, refused, maxLength, secret = false, end }: {
  label: string
  value: string
  onChange: (value: string) => void
  refused: boolean
  maxLength: number
  secret?: boolean
  /** What sits at the field's end, inside its card: the password's copy icon. */
  end?: ReactNode
}) {
  const { hint } = useSend()
  const id = useId()
  const input = useRef<HTMLInputElement>(null)
  useFitText(secret ? input : NO_FIELD, value, true)
  return (
    <div>
      <div className="flex items-center justify-between">
        <label htmlFor={id} className="text-sm font-semibold text-slate-600">{label}</label>
        <button
          type="button"
          aria-label={`Edit ${label}`}
          className="min-h-10 rounded-lg px-3 text-sm font-semibold text-blue-600 active:bg-blue-50 disabled:text-slate-400"
          disabled={!!hint}
          onClick={() => {
            input.current?.focus()
            input.current?.select()
          }}
        >
          Edit
        </button>
      </div>
      <div className={cx('flex items-center gap-2 rounded-xl bg-white px-3 shadow-sm ring-1', refused ? 'ring-2 ring-red-500' : 'ring-slate-200 focus-within:ring-2 focus-within:ring-blue-500')}>
        <input
          ref={input}
          id={id}
          aria-invalid={refused}
          readOnly={!!hint}
          {...blocked(hint)}
          value={value}
          maxLength={maxLength}
          autoComplete="off"
          autoCapitalize={secret ? 'off' : undefined}
          spellCheck={false}
          {...(secret ? IGNORED_BY_PASSWORD_MANAGERS : {})}
          onChange={(e) => onChange(e.target.value)}
          onKeyDown={(e) => e.key === 'Enter' && e.currentTarget.blur()}
          className={cx('min-h-12 w-full min-w-0 bg-transparent text-xl font-semibold outline-none', secret && 'font-mono', hint && 'cursor-not-allowed text-slate-400')}
        />
        {end}
      </div>
    </div>
  )
}

/**
 * Whether the router's screen shows the Wi-Fi as a QR code with its name: a switch, in a white card,
 * that shows what the appliance has and asks for the other at a tap, which changes nothing anyone
 * joins with, so it needs no confirm step. Read-only while the router can't be reached.
 */
function OnScreen({ on, set, busy }: { on: boolean; set: (on: boolean) => void; busy: boolean }) {
  const { hint } = useSend()
  return (
    <label className={cx('relative mt-3 flex min-h-12 items-center gap-3 rounded-xl bg-white px-3 shadow-sm', hint && 'text-slate-400')}>
      <span className="flex-1 font-semibold">Show on the router's screen</span>
      {busy && <Spinner />}
      <input
        type="checkbox"
        role="switch"
        checked={on}
        {...blocked(hint)}
        disabled={!!hint || busy}
        onChange={() => set(!on)}
        className="peer absolute inset-0 size-full cursor-pointer appearance-none opacity-0 disabled:cursor-not-allowed"
      />
      <span
        aria-hidden="true"
        className="relative h-7 w-12 shrink-0 rounded-full bg-slate-300 transition-colors peer-checked:bg-blue-600 peer-focus-visible:outline-2 peer-focus-visible:outline-offset-2 peer-focus-visible:outline-blue-600 after:absolute after:top-0.5 after:left-0.5 after:size-6 after:rounded-full after:bg-white after:shadow after:transition-transform peer-checked:after:translate-x-5"
      />
    </label>
  )
}

/** What the common password managers read as "not a password to save or fill in". */
const IGNORED_BY_PASSWORD_MANAGERS = { 'data-1p-ignore': true, 'data-lpignore': 'true', 'data-bwignore': true, 'data-form-type': 'other' }

/** No field to fit: the name keeps its size. */
const NO_FIELD = { current: null }

function Code({ name, password }: { name: string; password: string }) {
  const code = useMemo(() => qrCode(wifiText(name, password)), [name, password])
  return (
    <svg role="img" aria-label={`QR code to join ${name}`} viewBox={`-2 -2 ${code.size + 4} ${code.size + 4}`} shapeRendering="crispEdges" className="mx-auto size-52">
      <path d={code.path} className="fill-slate-900" />
    </svg>
  )
}

