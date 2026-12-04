// The household's Wi-Fi in a bottom sheet, opened from its tile on the Home tab (#157): the QR code a
// phone's camera joins with, the Wi-Fi's name, and its password with the copy icon right of it, where
// the browser can copy. Both are shown, since a visitor types what they see. The sheet reads the
// Wi-Fi live, so it follows a change.
//
// Everyone uses the same Wi-Fi and the same password: a visitor's device lands in Untrusted until
// someone puts it in a group.
import { useEffect, useMemo, useState } from 'react'
import { useLive } from '../api/live'
import { BottomSheet } from '../ui/BottomSheet'
import type { SheetProps } from '../ui/sheets'
import { qrCode, wifiText } from './wifiCode'

export function WifiSheet({ open, onClose }: SheetProps) {
  const wifi = useLive('wifi')?.[0]
  if (!wifi) return null
  const { name, password } = wifi.spec
  return (
    <BottomSheet open={open} onClose={onClose} label="Wi-Fi">
      <div className="rounded-2xl bg-white p-4 text-center shadow-sm">
        <Code name={name} password={password} />
        <h2 className="mt-3 text-xl font-bold break-words">{name}</h2>
        <div className="flex items-center justify-center gap-1">
          <p className="min-w-0 font-mono text-lg break-all">{password}</p>
          <CopyButton text={password} />
        </div>
      </div>
    </BottomSheet>
  )
}

function Code({ name, password }: { name: string; password: string }) {
  const code = useMemo(() => qrCode(wifiText(name, password)), [name, password])
  return (
    <svg role="img" aria-label={`QR code to join ${name}`} viewBox={`-2 -2 ${code.size + 4} ${code.size + 4}`} shapeRendering="crispEdges" className="mx-auto size-52">
      <path d={code.path} className="fill-slate-900" />
    </svg>
  )
}

/** The copy icon, two overlapping squares, which copies `text`; a check once it has. Only where the browser can copy. */
function CopyButton({ text }: { text: string }) {
  const [copied, setCopied] = useState(false)
  // A new password hasn't been copied.
  useEffect(() => setCopied(false), [text])
  if (!navigator.clipboard) return null
  const copy = () => navigator.clipboard.writeText(text).then(() => setCopied(true), () => setCopied(false))
  return (
    <button type="button" onClick={() => void copy()} aria-label={copied ? 'Copied' : 'Copy password'} className="flex size-10 shrink-0 items-center justify-center rounded-lg text-blue-600 active:bg-blue-50">
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" className="size-5" aria-hidden="true">
        {copied ? (
          <path d="M5 12.5l4.5 4.5L19 7.5" />
        ) : (
          <>
            <rect x="8" y="8" width="12" height="12" rx="2" />
            <path d="M16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2" />
          </>
        )}
      </svg>
    </button>
  )
}
