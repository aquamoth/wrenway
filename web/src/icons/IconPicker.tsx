// The icon picker (#223): a sheet over a device's or an access group's sheet, opened by a tap on the
// icon at its head (./IconButton.tsx). Before anything is typed it offers a short row of likely icons;
// the search finds any of Tabler's outline icons by its name or Tabler's tags (./search.ts). The
// catalog to search, and every icon's shape, load only once the picker opens (web/tabler.ts). A tap
// on an icon saves it at once and dismisses the picker; while the item has an icon of its own, the
// action bar offers its default back.
//
// The Upload tile, first among the likely icons, takes an image of one's own (#225): the appliance
// keeps a square PNG of it and answers its name, `upload:<hash>`, which the picker then saves as any
// icon picked. While the item shows an image of its own, it is the tile after Upload, marked.
import { useEffect, useState, type ChangeEvent, type ReactNode } from 'react'
import { catalog as loadCatalog } from 'virtual:tabler/drawn'
import { api } from '../api/client'
import { write } from '../api/write'
import { BottomSheet } from '../ui/BottomSheet'
import { cx } from '../ui/cx'
import { Section } from '../ui/Section'
import { Spinner } from '../ui/Spinner'
import type { SheetProps } from '../ui/sheets'
import { Icon } from './Icon'
import { parseIcon, tabler, UPLOAD_ICON } from './name'
import { search, type Entry } from './search'
import { loadAllShapes } from './shapes'

/** How many icons a search shows at most: more is too many to look through on a phone. */
const SHOWN = 96

export type PickerProps = SheetProps & {
  /** The icon the item has now: its own, or none. */
  current?: string | null
  /** What it shows without one of its own. */
  fallback: string
  /** The icons offered before anything is typed. */
  likely: string[]
  /** Saves the icon picked, or `null` for the default; true once the appliance took it. */
  save: (icon: string | null) => Promise<boolean>
}

export function IconPicker({ current, fallback, likely, save, open, onClose }: PickerProps) {
  const [query, setQuery] = useState('')
  const catalog = useCatalog()
  const pick = async (icon: string | null) => {
    if (await save(icon)) onClose()
  }
  const found = catalog && query.trim() ? search(catalog, query, SHOWN) : undefined
  const actions = current ? [{ label: 'Use the default icon', onClick: () => pick(null) }] : []
  return (
    <BottomSheet open={open} onClose={onClose} label="Choose an icon" actions={actions}>
      <h2 className="px-1 text-xl font-semibold">Choose an icon</h2>
      <div className="mt-4 rounded-xl bg-white px-3 shadow-sm ring-2 ring-transparent focus-within:ring-blue-500">
        <input
          type="search"
          aria-label="Search icons"
          placeholder="Search icons"
          value={query}
          autoComplete="off"
          onChange={(e) => setQuery(e.target.value)}
          className="min-h-12 w-full bg-transparent text-base outline-none"
        />
      </div>
      {!query.trim() ? (
        <Section title="Likely">
          <Grid icons={parseIcon(current)?.pack === 'upload' ? [current!, ...likely] : likely} current={current ?? fallback} pick={pick} lead={<UploadTile pick={pick} />} />
        </Section>
      ) : !found ? (
        <p className="mt-6 text-center text-slate-500">
          <Spinner />
        </p>
      ) : (
        <Section title="Found">
          {found.names.length ? <Grid icons={found.names.map(tabler)} current={current ?? fallback} pick={pick} /> : <p className="px-1 text-sm text-slate-500">No icon matches. Try another word.</p>}
          {found.total > found.names.length && <p className="mt-3 px-1 text-sm text-slate-500">Type more to see the other {found.total - found.names.length}.</p>}
        </Section>
      )}
    </BottomSheet>
  )
}

/** Icons to tap, in rows, after `lead`; the one the item shows now is marked. */
function Grid({ icons, current, pick, lead }: { icons: string[]; current: string; pick: (icon: string) => void; lead?: ReactNode }) {
  return (
    <div className="grid grid-cols-[repeat(auto-fill,minmax(3.5rem,1fr))] gap-2">
      {lead}
      {icons.map((icon) => {
        const parsed = parseIcon(icon)
        const name = parsed?.pack === 'tabler' ? parsed.icon : parsed?.pack === 'upload' ? 'Your image' : icon
        const chosen = icon === current
        return (
          <button
            key={icon}
            type="button"
            aria-label={name}
            aria-pressed={chosen}
            title={name}
            onClick={() => pick(icon)}
            className={cx('flex aspect-square items-center justify-center rounded-xl bg-white text-slate-700 shadow-sm active:bg-slate-100', chosen && 'ring-2 ring-blue-500')}
          >
            <Icon name={icon} fallback={icon} size={28} />
          </button>
        )
      })}
    </div>
  )
}

/** A tile that uploads an image of one's own, then picks it. The appliance's refusal goes to the notification bar. */
function UploadTile({ pick }: { pick: (icon: string) => Promise<void> }) {
  const [uploading, setUploading] = useState(false)
  const upload = async (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0]
    // The same file chosen again is a change again.
    e.target.value = ''
    if (!file) return
    setUploading(true)
    const { data } = await write(api.POST('/api/v1/icons', { body: file as never, bodySerializer: (body: unknown) => body as Blob, headers: { 'Content-Type': file.type || 'application/octet-stream' } }))
    if (data) await pick(data.status.icon)
    setUploading(false)
  }
  return (
    <label className="flex aspect-square cursor-pointer flex-col items-center justify-center gap-0.5 rounded-xl bg-white text-xs text-blue-600 shadow-sm focus-within:ring-2 focus-within:ring-blue-500 active:bg-slate-100">
      <input type="file" accept="image/png,image/jpeg,image/webp" aria-label="Upload an image" disabled={uploading} onChange={upload} className="sr-only" />
      {uploading ? <Spinner /> : <Icon name={UPLOAD_ICON} fallback={UPLOAD_ICON} size={24} />}
      Upload
    </label>
  )
}

/** The catalog to search, once loaded; every icon's shape loads with it, to draw what it finds. */
function useCatalog(): Entry[] | undefined {
  const [catalog, setCatalog] = useState<Entry[]>()
  useEffect(() => {
    let live = true
    // One that fails to load (the appliance out of reach) leaves the spinner; the picker opened again asks again.
    Promise.all([loadCatalog(), loadAllShapes()]).then(
      ([entries]) => live && setCatalog(entries),
      () => {},
    )
    return () => {
      live = false
    }
  }, [])
  return catalog
}
