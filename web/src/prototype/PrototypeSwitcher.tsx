// PROTOTYPE, throwaway: the floating bar that flips between a prototype's screens (a tap, or the
// arrow keys), keeping the screen in the address (`?screen=`). Never drawn in a production build.
import { useEffect } from 'react'

export function PrototypeSwitcher({ screens, current, onChange, at }: { screens: { key: string; name: string }[]; current: string; onChange: (key: string) => void; at: React.CSSProperties }) {
  const i = Math.max(0, screens.findIndex((v) => v.key === current))
  const go = (step: number) => onChange(screens[(i + step + screens.length) % screens.length].key)
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement
      if (t.closest('input, textarea, [contenteditable]')) return
      if (e.key === 'ArrowLeft') go(-1)
      if (e.key === 'ArrowRight') go(1)
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  })
  if (import.meta.env.PROD) return null
  return (
    <div className="fixed z-30 flex items-center gap-0.5 rounded-full bg-black p-1 text-sm whitespace-nowrap text-white shadow-lg ring-2 ring-yellow-400" style={at}>
      {screens.map((s) => (
        <button key={s.key} type="button" aria-pressed={s.key === current} onClick={() => onChange(s.key)} className={s.key === current ? 'rounded-full bg-yellow-400 px-3 py-1 font-semibold text-black' : 'rounded-full px-3 py-1'}>
          {s.name}
        </button>
      ))}
    </div>
  )
}
