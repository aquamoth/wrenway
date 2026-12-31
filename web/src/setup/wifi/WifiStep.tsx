// The Wi-Fi step, grown from the Wi-Fi page on prototype/first-boot-journey: the household's Wi-Fi,
// a name and a password, both suggested and edited in place. No radio details: those belong to each
// radio's own page later.
//
// A built-in radio or a trusted access point brings in the shared settings.
// The owner configures only the access points that Wrenway does not manage.
//
// Each field saves as it is typed, as every inline field does; "New name" and "New password" ask the
// appliance for another suggestion and save it. A value the appliance refuses outlines its field red
// and Next says what it needs, so the page is left only with what is saved.
//
// On a box with a radio of its own it asks which country the box is in (#274), with the one the time
// zone suggests preselected: a pick saves at once, and Next saves the one shown if none is saved yet.
// Without an answer the radio stays on 2.4 GHz. A box served only by access points isn't asked.
import { useState } from 'react'
import { api, isUnreachable, MAX_WIFI_NAME, MAX_WIFI_PASSWORD, type Schemas } from '../../api/client'
import { useLive } from '../../api/live'
import { IN_PLACE, write } from '../../api/write'
import { cx } from '../../ui/cx'
import { InlineField } from '../../ui/InlineField'
import { blocked, useSend } from '../../ui/send'
import { Spinner } from '../../ui/Spinner'
import { needs as refusedNeeds, type WifiField } from '../../wifi/change'
import { useSystem } from '../../system/install'
import { CountryPicker } from '../../wifi/CountryPicker'
import { UNUSABLE } from '../../wifi/radioLine'
import { wifiInstructions } from './coverage'
import { StepActions, type StepProps } from '../step'

export function WifiStep({ next }: StepProps) {
  const wifi = useLive('wifi')?.[0]
  const found = useLive('infrastructure')
  const unusable = useSystem()?.wifi_unusable
  // What each field needs, while the appliance refuses what was typed in it.
  const [needs, setNeeds] = useState<Record<WifiField, string | null>>({ name: null, password: null })
  const [copied, setCopied] = useState(false)
  // The country picked, shown until the live Wi-Fi has it.
  const [picked, setPicked] = useState<string | null>(null)

  const { hint, pending, send } = useSend()

  const change = async (spec: Schemas['WifiSpecPatch']) => {
    // Next says what a refused value needs; the client's words for a request that didn't get through
    // go over the screen, since they are not the value's fault.
    const { refusal: error } = await write(api.PATCH('/api/v1/wifi', { body: { spec } }), IN_PLACE)
    if (error && isUnreachable(error)) return false
    if (spec.name !== undefined) setNeeds((n) => ({ ...n, name: error ? refusedNeeds('name', spec.name ?? '') : null }))
    if (spec.password !== undefined) {
      setNeeds((n) => ({ ...n, password: error ? refusedNeeds('password', spec.password ?? '') : null }))
      setCopied(false)
    }
    return !error
  }
  const suggest = async (field: WifiField) => {
    // A read, but one a tap sends, as part of the change: it says so when it doesn't get through.
    const { data } = await write(api.GET('/api/v1/wifi/suggestion'))
    if (data) await change({ [field]: data[field] })
  }
  /** "New name" or "New password": a suggestion from the appliance, saved; it sends a request. */
  const suggestButton = (field: WifiField, text: string) => (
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

  const points = found?.filter((item) => wifi?.status.access_points.includes(item.id))
  const builtIn = !!wifi?.status.built_in
  const country = picked ?? wifi?.spec.country ?? wifi?.status.suggested_country ?? ''
  const pickCountry = (code: string) => {
    setPicked(code)
    return change({ country: code })
  }
  const onNext = async () => {
    if (builtIn && country && country !== wifi?.spec.country && !(await pickCountry(country))) return false
    return next()
  }
  const needed = needs.name ?? needs.password
  const label = needed ? `Next · needs ${needed}` : 'Next'

  return (
    <div>
      {wifi && points && (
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
          {builtIn && (
            <div className="mt-6">
              <CountryPicker value={country} onChange={(code) => void pickCountry(code)} />
            </div>
          )}
          <div className="mt-6 space-y-2 text-slate-600" role="status">
            {wifiInstructions(points).map((line) => <p key={line}>{line}</p>)}
            {unusable && <p>{UNUSABLE}</p>}
            {wifi.status.access_points.length === 0 && !unusable && <p>No access points are serving this Wi-Fi. Your settings will be saved.</p>}
          </div>
        </>
      )}
      <StepActions actions={[{ label, primary: true, leaves: true, disabled: needed !== null, onClick: onNext }]} />
    </div>
  )
}

const textButton = 'mt-2 min-h-10 rounded-lg px-2 text-sm font-semibold text-blue-600'
