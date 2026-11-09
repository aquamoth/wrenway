// PROTOTYPE — device and group headers. Round 8 tried three ways to edit name, icon and group; round 9 keeps
// variant 1 (display-only header, then Pause and Edit as two equal buttons) for both pages. The others are in history.
import { useEffect, useState, type ReactNode } from 'react'
import { useStore } from './store'
import { ICON_CHOICES, type Device, type Group } from './mock'
import { Btn, Icon, PauseButton, PauseToggle, cx, devicesIn, groupById, iconOf } from './ui'
import { fmtIn } from './mock'

/** A full-height layer over the sheet, for one focused edit. */
function Overlay({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
  useEffect(() => {
    const h = (e: KeyboardEvent) => e.key === 'Escape' && onClose()
    window.addEventListener('keydown', h)
    return () => window.removeEventListener('keydown', h)
  }, [onClose])
  return (
    <div className="fixed inset-0 z-50 flex items-end justify-center bg-black/40 md:items-center" onClick={onClose}>
      <div onClick={(e) => e.stopPropagation()} className="pb-safe flex max-h-[92dvh] w-full flex-col rounded-t-3xl bg-white md:max-w-lg md:rounded-3xl">
        <div className="flex items-center justify-between border-b border-slate-100 px-5 py-3">
          <h2 className="text-lg font-bold">{title}</h2>
          <button onClick={onClose} className="min-h-11 rounded-xl px-4 font-semibold text-blue-600">Done</button>
        </div>
        <div className="overflow-y-auto px-5 pt-4 pb-8">{children}</div>
      </div>
    </div>
  )
}

/** Shrink a camera photo to a square thumbnail so it fits in memory and in a backup. */
function toThumb(file: File): Promise<string> {
  return new Promise((ok, fail) => {
    const img = new Image()
    img.onload = () => {
      const n = 160
      const c = document.createElement('canvas')
      c.width = c.height = n
      const side = Math.min(img.width, img.height)
      c.getContext('2d')!.drawImage(img, (img.width - side) / 2, (img.height - side) / 2, side, side, 0, 0, n, n)
      URL.revokeObjectURL(img.src)
      ok(c.toDataURL('image/jpeg', 0.8))
    }
    img.onerror = fail
    img.src = URL.createObjectURL(file)
  })
}

/** Name and icon together, with room for a thumb. */
function EditIdentity({ title, icon, setIcon, name, setName, canRename, onClose, children }: {
  title: string; icon: string; setIcon: (i: string) => void; name: string; setName: (n: string) => void; canRename: boolean; onClose: () => void; children?: ReactNode
}) {
  const photo = async (e: React.ChangeEvent<HTMLInputElement>) => { const f = e.target.files?.[0]; if (f) setIcon(await toThumb(f)) }
  const btn = 'flex min-h-12 cursor-pointer items-center justify-center gap-2 rounded-xl bg-slate-100 font-semibold active:bg-slate-200'
  return (
    <Overlay title={title} onClose={onClose}>
      <div className="flex justify-center"><Icon value={icon} className="text-7xl" size="size-24" /></div>
      <label className="mt-4 block text-sm font-medium text-slate-500">Name
        <input value={name} disabled={!canRename} onChange={(e) => setName(e.target.value)} className="mt-1 block min-h-12 w-full rounded-xl border border-slate-300 px-3 text-lg text-slate-900 disabled:bg-slate-100 disabled:text-slate-500" />
      </label>
      {!canRename && <p className="mt-1 text-xs text-slate-500">Built-in groups keep their name.</p>}
      {children}
      <div className="mt-5 text-sm font-medium text-slate-500">Icon</div>
      <div className="mt-1 grid grid-cols-2 gap-2">
        <label className={btn}>📷 Take photo<input type="file" accept="image/*" capture="environment" className="hidden" onChange={photo} /></label>
        <label className={btn}>🖼 Choose photo<input type="file" accept="image/*" className="hidden" onChange={photo} /></label>
      </div>
      <div className="mt-3 grid grid-cols-5 gap-2">
        {ICON_CHOICES.map((i) => <button key={i} onClick={() => setIcon(i)} className={cx('flex aspect-square items-center justify-center rounded-2xl text-4xl', icon === i ? 'bg-blue-100 ring-2 ring-blue-500' : 'bg-slate-50')}>{i}</button>)}
      </div>
    </Overlay>
  )
}

/** One big row per group. Picking a row moves the device and closes. */
function GroupPicker({ d, onClose }: { d: Device; onClose: () => void }) {
  const { s, d: dispatch } = useStore()
  const cur = groupById(s, d.groupId)
  const groups = s.groups.filter((g) => g.kind !== 'blackhole')
  const hole = s.groups.find((g) => g.kind === 'blackhole')!
  const pick = (g: Group) => { if (g.id !== d.groupId) dispatch({ t: 'move', deviceId: d.id, groupId: g.id }); onClose() }
  const row = (g: Group, extra?: string) => (
    <button key={g.id} onClick={() => pick(g)} className={cx('flex min-h-16 w-full items-center gap-3 px-3 text-left active:bg-slate-50', g.id === d.groupId && 'bg-blue-50')}>
      <Icon value={g.icon} className="text-3xl" size="size-10" />
      <span className="min-w-0 flex-1"><span className="block font-semibold">{g.name}</span><span className="block text-xs text-slate-500">{extra ?? `${devicesIn(s, g.id).length} devices`}</span></span>
      {g.id === d.groupId && <span className="text-xl text-blue-600">✓</span>}
    </button>
  )
  return (
    <Overlay title={cur.kind === 'untrusted' ? `Promote ${d.name}` : `Group for ${d.name}`} onClose={onClose}>
      <div className="divide-y divide-slate-100 overflow-hidden rounded-2xl border border-slate-200">
        {groups.map((g) => row(g, g.kind === 'untrusted' ? 'Slow internet, cut off at home' : g.kind === 'visitors' ? 'Good internet, cut off at home' : undefined))}
      </div>
      <div className="mt-5 overflow-hidden rounded-2xl border border-slate-300">
        {s.role === 'owner' ? row(hole, 'Seems online, but every packet is dropped.') : (
          <div className="flex min-h-16 w-full items-center gap-3 px-3 opacity-50">
            <Icon value={hole.icon} className="text-3xl" size="size-10" />
            <span className="min-w-0 flex-1"><span className="block font-semibold">{hole.name}</span><span className="block text-xs text-slate-500">Only an owner can send a device here.</span></span>
            <span className="text-lg">🔒</span>
          </div>
        )}
      </div>
    </Overlay>
  )
}

const BuiltIn = () => <span className="ml-1 rounded bg-slate-200 px-1.5 align-middle text-[11px] font-semibold text-slate-600">built-in</span>

/** Display only: icon, name and a line below. Changes go through the Edit button under it. */
function Head({ icon, name, tag, sub }: { icon: string; name: string; tag?: ReactNode; sub?: ReactNode }) {
  return (
    <div className="flex items-center gap-3 pr-11">
      <Icon value={icon} />
      <span className="min-w-0 flex-1">
        <span className="block truncate text-xl font-semibold">{name}{tag}</span>
        {sub}
      </span>
    </div>
  )
}

export function DeviceHeader({ d }: { d: Device }) {
  const { s, d: dispatch } = useStore()
  const g = groupById(s, d.groupId)
  const [layer, setLayer] = useState<null | 'identity' | 'group'>(null)
  const groupLine = <span className="flex items-center gap-1.5"><Icon value={g.icon} className="text-base leading-none" size="size-5" />{g.name}</span>
  return (
    <div>
      <Head icon={iconOf(d)} name={d.name} sub={<span className="block text-sm text-slate-600">
        {groupLine}
        {d.paused && <span className="mt-0.5 flex items-center gap-1.5 text-xs font-semibold text-red-700"><span className="size-2 rounded-full bg-red-500" />Paused, until someone resumes</span>}
        {d.thisDevice && <span className="block text-xs font-semibold text-blue-700">This is the phone you're holding</span>}
        {d.firstSeen && <span className="block text-xs text-slate-500">First seen {fmtIn(d.firstSeen, s.now)}</span>}
      </span>} />
      <div className="mt-4 grid grid-cols-2 gap-2">
        <PauseToggle wide paused={!!d.paused} toggle={() => dispatch({ t: d.paused ? 'resumeDevice' : 'pauseDevice', deviceId: d.id })} />
        <Btn onClick={() => setLayer('identity')}>✎ Edit</Btn>
      </div>
      {g.kind === 'untrusted' && <Btn tone="primary" className="mt-2 w-full" onClick={() => setLayer('group')}>Promote to a group…</Btn>}
      {(layer === 'identity' || (layer === 'group' && g.kind !== 'untrusted')) && (
        <EditIdentity title="Edit device" icon={iconOf(d)} name={d.name} canRename onClose={() => setLayer(null)}
          setIcon={(icon) => dispatch({ t: 'setIcon', deviceId: d.id, icon })} setName={(name) => dispatch({ t: 'renameDevice', deviceId: d.id, name })}>
          <button onClick={() => setLayer('group')} className="mt-4 flex min-h-14 w-full items-center gap-3 rounded-xl border border-slate-300 px-3 text-left active:bg-slate-50">
            <span className="text-sm font-medium text-slate-500">Group</span><span className="flex flex-1 justify-end">{groupLine}</span><span className="text-xl text-slate-300">›</span>
          </button>
        </EditIdentity>
      )}
      {layer === 'group' && <GroupPicker d={d} onClose={() => setLayer(g.kind === 'untrusted' ? null : 'identity')} />}
    </div>
  )
}

export function GroupHeader({ g }: { g: Group }) {
  const { s, d } = useStore()
  const [editing, setEditing] = useState(false)
  const builtIn = g.kind === 'untrusted' || g.kind === 'visitors'
  const n = devicesIn(s, g.id).length
  return (
    <div>
      <Head icon={g.icon} name={g.name} tag={builtIn && <BuiltIn />} sub={<span className="block text-sm text-slate-600">{n} device{n === 1 ? '' : 's'}</span>} />
      <div className="mt-4 grid grid-cols-2 gap-2"><PauseButton g={g} wide /><Btn onClick={() => setEditing(true)}>✎ Edit</Btn></div>
      {editing && (
        <EditIdentity title="Edit group" icon={g.icon} name={g.name} canRename={!builtIn} onClose={() => setEditing(false)}
          setIcon={(icon) => d({ t: 'setGroupIcon', groupId: g.id, icon })} setName={(name) => d({ t: 'rename', groupId: g.id, name })} />
      )}
    </div>
  )
}
