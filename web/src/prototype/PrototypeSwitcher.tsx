// PROTOTYPE, throwaway: the floating bar that flips between a prototype's variants (← →, or the arrow
// keys), keeping the variant in the address (`?variant=`). Never drawn in a production build.
import { useEffect } from 'react'

export function PrototypeSwitcher({ variants, current, onChange }: { variants: { key: string; name: string }[]; current: string; onChange: (key: string) => void }) {
  const i = Math.max(0, variants.findIndex((v) => v.key === current))
  const go = (step: number) => onChange(variants[(i + step + variants.length) % variants.length].key)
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
    <div className="fixed bottom-20 left-1/2 z-50 flex -translate-x-1/2 items-center gap-1 rounded-full bg-black px-2 py-1.5 text-sm text-white shadow-lg ring-2 ring-yellow-400">
      <button type="button" onClick={() => go(-1)} className="px-2" aria-label="Previous variant">←</button>
      <span className="px-1 whitespace-nowrap">{variants[i].key} — {variants[i].name}</span>
      <button type="button" onClick={() => go(1)} className="px-2" aria-label="Next variant">→</button>
    </div>
  )
}
