// The household Wi-Fi on the Network tab, to share with a visitor, as the Share Wi-Fi card on
// prototype/daily-phone-ui: a QR code a phone's camera joins with, the Wi-Fi's name and its password,
// both shown, since a visitor types what they see. Under them, Share hands both to the phone's share
// sheet; a browser without one copies the password instead, and says so in the button.
//
// Everyone uses the same Wi-Fi and the same password: a visitor's device lands in Untrusted until
// someone puts it in a group.
import { useEffect, useMemo, useState } from 'react'
import type { Wifi } from '../../api/client'
import { Section } from '../../ui/Section'
import { qrCode, wifiText } from './wifiCode'

export function WifiCard({ wifi }: { wifi: Wifi }) {
  const { name, password } = wifi.spec
  const code = useMemo(() => qrCode(wifiText(name, password)), [name, password])
  return (
    <Section title="Wi-Fi">
      <div className="rounded-2xl bg-white p-4 text-center shadow-sm">
        <svg role="img" aria-label={`QR code to join ${name}`} viewBox={`-2 -2 ${code.size + 4} ${code.size + 4}`} shapeRendering="crispEdges" className="mx-auto size-52">
          <path d={code.path} className="fill-slate-900" />
        </svg>
        <p className="text-sm text-slate-500">Point a phone's camera at the code</p>
        <p className="mt-3 text-xl font-bold break-words">{name}</p>
        <p className="font-mono text-lg break-all">{password}</p>
        <ShareButton name={name} password={password} />
      </div>
    </Section>
  )
}

function ShareButton({ name, password }: { name: string; password: string }) {
  const [copied, setCopied] = useState(false)
  // A new password hasn't been copied.
  useEffect(() => setCopied(false), [password])

  if (typeof navigator.share === 'function') {
    const share = () => navigator.share({ title: name, text: `Wi-Fi: ${name}\nPassword: ${password}` }).catch(() => {})
    return (
      <button type="button" onClick={() => void share()} className={textButton}>
        <span aria-hidden="true">📤 </span>Share
      </button>
    )
  }
  // Offered only where the browser can copy.
  if (!navigator.clipboard) return null
  const copy = () => navigator.clipboard.writeText(password).then(() => setCopied(true), () => setCopied(false))
  return (
    <button type="button" onClick={() => void copy()} className={textButton}>
      <span aria-hidden="true">{copied ? '✓ ' : '⧉ '}</span>
      {copied ? 'Copied' : 'Copy password'}
    </button>
  )
}

const textButton = 'mt-3 min-h-10 rounded-lg px-3 text-sm font-semibold text-blue-600 active:bg-blue-50'
