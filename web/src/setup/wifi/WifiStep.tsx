// The Wi-Fi step, grown from the Wi-Fi page on prototype/first-boot-journey: the household's Wi-Fi,
// a name and a password, both suggested and edited in place. No radio details: those belong to each
// radio's own page later.
//
// The wizard has this step only once there is Wi-Fi to configure: in this build, once an access point
// is trusted, which brings the Wi-Fi in with a suggestion the appliance made and saved, so every
// browser shows the same one. The access points are set up by hand and the router can't change them,
// so the page asks the owner to set the same name and password on each of them.
//
// Each field saves as it is typed, as every inline field does; "New name" and "New password" ask the
// appliance for another suggestion and save it. A value the appliance refuses outlines its field red
// and Next says what it needs, so the page is left only with what is saved.
import { useState } from 'react'
import { api, isUnreachable, MAX_WIFI_NAME, MAX_WIFI_PASSWORD, MIN_WIFI_PASSWORD, type Schemas } from '../../api/client'
import { useLive } from '../../api/live'
import { IN_PLACE, write } from '../../api/write'
import { cx } from '../../ui/cx'
import { InlineField } from '../../ui/InlineField'
import { blocked, useSend } from '../../ui/send'
import { Spinner } from '../../ui/Spinner'
import { StepActions, type StepProps } from '../step'

type Field = keyof Schemas['WifiSpecPatch']

export function WifiStep({ next }: StepProps) {
  const wifi = useLive('wifi')?.[0]
  const found = useLive('infrastructure')
  // What each field needs, while the appliance refuses what was typed in it.
  const [needs, setNeeds] = useState<Record<Field, string | null>>({ name: null, password: null })
  const [copied, setCopied] = useState(false)

  const { hint, pending, send } = useSend()

  const change = async (spec: Schemas['WifiSpecPatch']) => {
    // Next says what a refused value needs; the client's words for a request that didn't get through
    // go over the screen, since they are not the value's fault.
    const { refusal: error } = await write(api.PATCH('/api/v1/wifi', { body: { spec } }), IN_PLACE)
    if (error && isUnreachable(error)) return false
    if (spec.name !== undefined) setNeeds((n) => ({ ...n, name: error ? 'a shorter name' : null }))
    if (spec.password !== undefined) {
      setNeeds((n) => ({ ...n, password: error ? passwordNeeds(spec.password ?? '') : null }))
      setCopied(false)
    }
    return !error
  }
  const suggest = async (field: Field) => {
    // A read, but one a tap sends, as part of the change: it says so when it doesn't get through.
    const { data } = await write(api.GET('/api/v1/wifi/suggestion'))
    if (data) await change({ [field]: data[field] })
  }
  /** "New name" or "New password": a suggestion from the appliance, saved; it sends a request. */
  const suggestButton = (field: Field, text: string) => (
    <button
      type="button"
      {...blocked(hint)}
      aria-busy={pending === field || undefined}
      onClick={() => send(field, () => suggest(field))}
      className={cx(textButton, hint ? 'cursor-not-allowed opacity-40' : 'active:bg-blue-50')}
    >
      <span aria-hidden="true">🎲 </span>
      {text}
      {pending === field && <Spinner className="ml-2" />}
    </button>
  )

  const byHand = (wifi?.status.access_points ?? []).map((id) => found?.find((item) => item.id === id)?.spec.name).filter((name) => name !== undefined)
  const needed = needs.name ?? needs.password
  const label = needed ? `Next · needs ${needed}` : 'Next'

  return (
    <div>
      {/* Drawn once both have arrived, so the request to set them by hand is there from the start. */}
      {wifi && found && (
        <>
          <div className="text-sm font-semibold text-slate-500">Wi-Fi name</div>
          <p className="text-sm text-slate-500">What everyone sees in their list of Wi-Fi networks.</p>
          <div className="mt-2">
            <InlineField label="Wi-Fi name" value={wifi.spec.name} save={(name) => change({ name })} maxLength={MAX_WIFI_NAME} />
            {suggestButton('name', 'New name')}
          </div>
          <div className="mt-6 text-sm font-semibold text-slate-500">Wi-Fi password</div>
          <p className="text-sm text-slate-500">Each phone, laptop or TV asks for it once.</p>
          <div className="mt-2">
            <InlineField label="Wi-Fi password" value={wifi.spec.password} save={(password) => change({ password })} maxLength={MAX_WIFI_PASSWORD} secret />
            <div className="flex justify-between">
              {suggestButton('password', 'New password')}
              {/* Offered only where the browser can copy. */}
              {navigator.clipboard && (
                <button
                  type="button"
                  onClick={() => navigator.clipboard.writeText(wifi.spec.password).then(() => setCopied(true), () => setCopied(false))}
                  className={cx(textButton, 'active:bg-blue-50')}
                >
                  <span aria-hidden="true">{copied ? '✓ ' : '⧉ '}</span>
                  {copied ? 'Copied' : 'Copy'}
                </button>
              )}
            </div>
          </div>
          <p className="mt-6 text-slate-600">
            {byHand.length > 0
              ? `The router can't change ${list(byHand)}: set the same name and password on ${byHand.length > 1 ? 'each of them' : 'it'} by hand.`
              : "The router can't change an access point set up by hand: set the same name and password on each one you trust."}
          </p>
        </>
      )}
      <StepActions actions={[{ label, primary: true, leaves: true, disabled: needed !== null, onClick: next }]} />
    </div>
  )
}

/** What a password the appliance refused needs, in the words of a button: the right length, or plain characters. */
function passwordNeeds(password: string): string {
  const length = password.length
  return length < MIN_WIFI_PASSWORD || length > MAX_WIFI_PASSWORD
    ? `${MIN_WIFI_PASSWORD} to ${MAX_WIFI_PASSWORD} characters`
    : 'letters without accents'
}

/** Names in a sentence: `a`, `a or b`, `a, b or c`. */
function list(names: string[]): string {
  return names.length > 1 ? `${names.slice(0, -1).join(', ')} or ${names[names.length - 1]}` : names[0]
}

const textButton = 'mt-2 min-h-10 rounded-lg px-2 text-sm font-semibold text-blue-600'
