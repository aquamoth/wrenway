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
import { api, MAX_WIFI_NAME, MAX_WIFI_PASSWORD, MIN_WIFI_PASSWORD, type Schemas } from '../../api/client'
import { useLive } from '../../api/live'
import { InlineField } from '../../ui/InlineField'
import { StepActions, type StepProps } from '../step'

type Field = keyof Schemas['WifiSpecPatch']

export function WifiStep({ next }: StepProps) {
  const wifi = useLive('wifi')?.[0]
  const found = useLive('infrastructure')
  const [refused, setRefused] = useState<Record<Field, boolean>>({ name: false, password: false })
  const [copied, setCopied] = useState(false)

  const change = async (spec: Schemas['WifiSpecPatch']) => {
    const { error } = await api.PATCH('/api/v1/wifi', { body: { spec } })
    for (const field of Object.keys(spec) as Field[]) setRefused((r) => ({ ...r, [field]: !!error }))
    if (spec.password !== undefined) setCopied(false)
    return !error
  }
  const suggest = async (field: Field) => {
    const { data } = await api.GET('/api/v1/wifi/suggestion')
    if (data) await change({ [field]: data[field] })
  }

  const byHand = (wifi?.status.access_points ?? []).map((id) => found?.find((item) => item.id === id)?.spec.name).filter((name) => name !== undefined)
  const label = refused.name
    ? 'Next · needs a shorter name'
    : refused.password ? `Next · needs ${MIN_WIFI_PASSWORD} to ${MAX_WIFI_PASSWORD} characters` : 'Next'

  return (
    <div>
      {wifi && (
        <>
          <div className="text-sm font-semibold text-slate-500">Wi-Fi name</div>
          <p className="text-sm text-slate-500">What everyone sees in their list of Wi-Fi networks.</p>
          <div className="mt-2">
            <InlineField label="Wi-Fi name" value={wifi.spec.name} save={(name) => change({ name })} maxLength={MAX_WIFI_NAME} />
            <button type="button" onClick={() => void suggest('name')} className={textButton}>
              <span aria-hidden="true">🎲 </span>New name
            </button>
          </div>
          <div className="mt-6 text-sm font-semibold text-slate-500">Wi-Fi password</div>
          <p className="text-sm text-slate-500">Each phone, laptop or TV asks for it once.</p>
          <div className="mt-2">
            <InlineField label="Wi-Fi password" value={wifi.spec.password} save={(password) => change({ password })} maxLength={MAX_WIFI_PASSWORD} secret />
            <div className="flex justify-between">
              <button type="button" onClick={() => void suggest('password')} className={textButton}>
                <span aria-hidden="true">🎲 </span>New password
              </button>
              {/* Offered only where the browser can copy. */}
              {navigator.clipboard && (
                <button
                  type="button"
                  onClick={() => navigator.clipboard.writeText(wifi.spec.password).then(() => setCopied(true), () => setCopied(false))}
                  className={textButton}
                >
                  <span aria-hidden="true">{copied ? '✓ ' : '⧉ '}</span>
                  {copied ? 'Copied' : 'Copy'}
                </button>
              )}
            </div>
          </div>
          {byHand.length > 0 && (
            <p className="mt-6 text-slate-600">
              The router can't change {list(byHand)}: set the same name and password on {byHand.length > 1 ? 'each of them' : 'it'} by hand.
            </p>
          )}
        </>
      )}
      <StepActions actions={[{ label, primary: true, leaves: true, disabled: refused.name || refused.password, onClick: () => void next() }]} />
    </div>
  )
}

/** Names in a sentence: `a`, `a or b`, `a, b or c`. */
function list(names: string[]): string {
  return names.length > 1 ? `${names.slice(0, -1).join(', ')} or ${names[names.length - 1]}` : names[0]
}

const textButton = 'mt-2 min-h-10 rounded-lg px-2 text-sm font-semibold text-blue-600 active:bg-blue-50'
