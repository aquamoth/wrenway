// What a phone that ran setup over the box's own Wi-Fi sees once Activate has taken that Wi-Fi away
// (#301): the next step fills the screen, not a strip at its top, until the page reaches the router
// again. Under the Wi-Fi tile's icon, the household Wi-Fi's name, its password with Copy password,
// which the phone's Wi-Fi settings take by paste (a web page can't join a Wi-Fi nor open those
// settings), and the time left before the box reverts.
import { useEffect, useState } from 'react'

export function JoinScreen({ name, password, left }: { name: string; password: string; left: string }) {
  const [copied, setCopied] = useState(false)
  useEffect(() => setCopied(false), [password])
  const canCopy = !!navigator.clipboard
  const copy = () => navigator.clipboard.writeText(password).then(() => setCopied(true), () => setCopied(false))
  return (
    <div role="alert" className="pt-safe fixed inset-0 z-[60] flex flex-col items-center justify-center gap-6 bg-slate-50 px-6 text-center text-slate-900">
      <span className="text-7xl" aria-hidden="true">📶</span>
      <h1 className="text-3xl font-bold break-words">Join {name}</h1>
      <p className="font-mono text-lg break-words select-all">{password}</p>
      {canCopy && (
        <button
          type="button"
          onClick={() => void copy()}
          className="min-h-14 w-full max-w-sm rounded-2xl bg-blue-600 px-2 text-lg font-bold text-white active:bg-blue-700"
        >
          {copied ? 'Copied' : 'Copy password'}
        </button>
      )}
      <p className="text-lg">Then come back to this page</p>
      <p className="text-slate-500">{left} left</p>
    </div>
  )
}
