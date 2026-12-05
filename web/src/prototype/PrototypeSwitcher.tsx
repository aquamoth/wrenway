// PROTOTYPE, throwaway: the floating bar that flips a prototype's choices, one group of buttons per
// choice (its screen, its variant…), each kept in the address by the prototype. The arrow keys flip
// the first group: ← →; and the second: ↑ ↓. Never drawn in a production build.
import { useEffect } from 'react'

export type SwitcherGroup = { label: string; options: { key: string; name: string }[]; current: string; onChange: (key: string) => void }

export function PrototypeSwitcher({ groups, at }: { groups: SwitcherGroup[]; at: React.CSSProperties }) {
  useEffect(() => {
    const flip = (g: SwitcherGroup | undefined, step: number) => {
      if (!g) return
      const i = Math.max(0, g.options.findIndex((o) => o.key === g.current))
      g.onChange(g.options[(i + step + g.options.length) % g.options.length].key)
    }
    const onKey = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement
      if (t.closest('input, textarea, [contenteditable]')) return
      if (e.key === 'ArrowLeft') flip(groups[0], -1)
      if (e.key === 'ArrowRight') flip(groups[0], 1)
      if (e.key === 'ArrowUp') flip(groups[1], -1)
      if (e.key === 'ArrowDown') flip(groups[1], 1)
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  })
  if (import.meta.env.PROD) return null
  return (
    <div className="fixed z-30 flex items-center gap-1.5" style={at}>
      {groups.map((g) => (
        <div key={g.label} role="group" aria-label={g.label} className="flex items-center gap-0.5 rounded-full bg-black p-1 text-sm whitespace-nowrap text-white shadow-lg ring-2 ring-yellow-400">
          {g.options.map((o) => (
            <button key={o.key} type="button" aria-pressed={o.key === g.current} onClick={() => g.onChange(o.key)} className={o.key === g.current ? 'rounded-full bg-yellow-400 px-3 py-1 font-semibold text-black' : 'rounded-full px-3 py-1'}>
              {o.name}
            </button>
          ))}
        </div>
      ))}
    </div>
  )
}
