// PROTOTYPE — everything around our pages that we don't control: device frames, the OS's Wi-Fi list and
// captive-portal sheet, browser chrome and the certificate warning. Generic on purpose; no vendor look.
import { useState, type ReactNode } from 'react'
import { cx } from '../ui'
import { SETUP_SSID, SETUP_IP, type Via } from './world'

/** The device the owner sets up from. Fixed elements inside stay inside (transform makes this their containing block). */
export function Device({ via, framed, zoom, children }: { via: Via; framed: boolean; zoom?: number; children: ReactNode }) {
  if (!framed) return <div className="fixed inset-0 flex flex-col [transform:translateZ(0)]">{children}</div>
  if (via === 'wifi') return (
    <div className="mx-auto w-fit shrink-0 rounded-[48px] bg-slate-900 p-3 shadow-2xl">
      <div className="relative flex h-[780px] w-[375px] flex-col overflow-hidden rounded-[36px] bg-white [transform:translateZ(0)]">
        <div className="flex h-8 shrink-0 items-center justify-between bg-white px-6 text-[11px] font-semibold"><span>9:41</span><span>📶 ▮▮▮</span></div>
        {children}
      </div>
    </div>
  )
  return (
    <div className="shrink-0" style={{ zoom }}>
      <div className="rounded-t-2xl bg-slate-800 p-3 pb-4 shadow-2xl">
        <div className="relative flex h-[640px] w-[1024px] flex-col overflow-hidden rounded bg-white [transform:translateZ(0)]">{children}</div>
      </div>
      <div className="-mx-8 h-4 rounded-b-2xl bg-slate-300" />
    </div>
  )
}

/** The scrolling page area: a container for @-queries, and an inner scroller so fixed children stay put. */
export function Screen({ children, className }: { children: ReactNode; className?: string }) {
  return (
    <div className="relative min-h-0 flex-1 [transform:translateZ(0)]">
      <div className={cx('@container absolute inset-0 overflow-y-auto', className)}>{children}</div>
    </div>
  )
}

// ---------- phone OS ----------
export function PhoneWifiList({ join }: { join: () => void }) {
  const row = (name: string, lock: boolean, on?: () => void) => (
    <button key={name} onClick={on} disabled={!on} className="flex w-full items-center gap-3 px-4 py-3 text-left disabled:text-slate-400">
      <span className="flex-1">{name}</span>{lock && <span className="text-xs">🔒</span>}<span>📶</span>
    </button>
  )
  return (
    <Screen className="bg-slate-100">
      <div className="px-4 pt-4 text-3xl font-bold">Wi-Fi</div>
      <div className="mx-4 mt-4 rounded-xl bg-white px-4 py-3">Wi-Fi <span className="float-right inline-block h-6 w-10 rounded-full bg-emerald-500" /></div>
      <div className="mt-6 px-8 text-xs text-slate-500 uppercase">Networks</div>
      <div className="mx-4 mt-1 divide-y divide-slate-100 rounded-xl bg-white">
        {row(SETUP_SSID, false, join)}
        {row('Neighbour-5G', true)}
        {row('Example-Guest', true)}
      </div>
    </Screen>
  )
}

/** The OS's captive-portal window: our plain-HTTP doorway is all it ever shows. */
export function CaptiveSheet({ children }: { children: ReactNode }) {
  return (
    <div className="flex min-h-0 flex-1 flex-col bg-slate-200">
      <div className="mt-2 flex min-h-0 flex-1 flex-col overflow-hidden rounded-t-2xl bg-white shadow">
        <div className="flex shrink-0 items-center border-b border-slate-200 px-4 py-2.5 text-sm">
          <span className="w-16 text-blue-600">Cancel</span>
          <span className="flex-1 text-center font-semibold">{SETUP_SSID}</span>
          <span className="w-16" />
        </div>
        <Screen>{children}</Screen>
      </div>
    </div>
  )
}

// ---------- laptop OS ----------
export function LaptopDesktop({ open }: { open: () => void }) {
  return (
    <div className="relative flex-1 bg-gradient-to-br from-sky-700 to-indigo-900">
      <button onClick={open} className="absolute top-4 right-4 w-80 rounded-xl bg-white/95 p-3 text-left text-sm shadow-xl">
        <div className="text-xs text-slate-500">Network · now</div>
        <div className="font-semibold">Sign in to the network</div>
        <div className="text-slate-600">Ethernet needs you to sign in. Click to open the browser.</div>
      </button>
      <div className="absolute inset-x-0 bottom-0 h-10 bg-black/30" />
    </div>
  )
}

// ---------- browser ----------
export function Browser({ url, secure, via, children }: { url: string; secure: 'http' | 'warn'; via: Via; children: ReactNode }) {
  const badge = secure === 'http'
    ? <span className="rounded bg-slate-200 px-1.5 text-[11px] text-slate-600">Not secure</span>
    : <span className="rounded bg-red-100 px-1.5 text-[11px] font-semibold text-red-700">⚠ Not secure</span>
  if (via === 'wifi') return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex shrink-0 items-center gap-2 border-b border-slate-200 bg-slate-50 px-3 py-2">
        <div className="flex min-w-0 flex-1 items-center justify-center gap-1.5 rounded-full bg-slate-200/80 px-3 py-1.5 text-sm">{badge}<span className="truncate">{url.replace(/^https?:\/\//, '')}</span></div>
      </div>
      <Screen>{children}</Screen>
    </div>
  )
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex h-9 shrink-0 items-end gap-1 bg-slate-200 px-2">
        <div className="rounded-t-lg bg-slate-50 px-4 py-1.5 text-xs">{url.includes('router.local') ? 'Router' : 'Router setup'}</div>
      </div>
      <div className="flex shrink-0 items-center gap-2 border-b border-slate-200 bg-slate-50 px-3 py-1.5">
        <span className="text-slate-400">‹ › ⟳</span>
        <div className="flex flex-1 items-center gap-2 rounded-full bg-white px-3 py-1 text-sm ring-1 ring-slate-200">{badge}<span>{url}</span></div>
      </div>
      <Screen>{children}</Screen>
    </div>
  )
}

/** A generic certificate interstitial. The real one belongs to the browser and differs per vendor. */
export function CertWarning({ proceed }: { proceed: () => void }) {
  const [adv, setAdv] = useState(false)
  return (
    <div className="mx-auto max-w-xl px-6 py-12 text-slate-700">
      <div className="text-5xl">⚠️</div>
      <h1 className="mt-4 text-2xl font-semibold text-slate-900">Your connection is not private</h1>
      <p className="mt-3 text-sm">The certificate for router.local is not trusted. Someone could be pretending to be this site.</p>
      <div className="mt-8 flex flex-wrap items-center gap-3">
        <button onClick={() => setAdv(!adv)} className="text-sm text-slate-600 underline">Advanced</button>
        <button className="ml-auto rounded-md bg-blue-600 px-4 py-2 text-sm font-semibold text-white">Back to safety</button>
      </div>
      {adv && <p className="mt-6 text-sm">This certificate is self-signed. <button onClick={proceed} className="text-blue-700 underline">Continue to router.local (unsafe)</button></p>}
    </div>
  )
}

export const doorwayUrl = `http://${SETUP_IP}/setup`
