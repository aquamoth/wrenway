// An icon's name, as a device's or an access group's spec keeps it (`spec.icon`, #223): a pack's
// prefix and an icon of that pack. Tabler Icons' outline set is bundled with the web UI
// (`tabler:device-laptop`); an image of one's own (#225) is `upload:` and its hash, which the appliance
// serves at /api/v1/icons/{hash}. The core checks the same form (crates/core/src/state/icons.rs); which
// icons the pack has, only the web UI knows.

const TABLER = 'tabler:'
const UPLOAD = 'upload:'
const WORDS = /^[a-z0-9]+(-[a-z0-9]+)*$/
const HASH = /^[0-9a-f]{64}$/

/** What an icon's name points at, or `undefined` for a name of no form the web UI draws. */
export type Parsed = { pack: 'tabler'; icon: string } | { pack: 'upload'; hash: string }

export function parseIcon(name: string | null | undefined): Parsed | undefined {
  if (name?.startsWith(TABLER)) {
    const icon = name.slice(TABLER.length)
    return WORDS.test(icon) ? { pack: 'tabler', icon } : undefined
  }
  if (name?.startsWith(UPLOAD)) {
    const hash = name.slice(UPLOAD.length)
    return HASH.test(hash) ? { pack: 'upload', hash } : undefined
  }
  return undefined
}

/** The name in Tabler's pack of the icon `name` names, when it is one of Tabler's. */
export function tablerIcon(name: string | null | undefined): string | undefined {
  const parsed = parseIcon(name)
  return parsed?.pack === 'tabler' ? parsed.icon : undefined
}

/** The name a spec keeps for one of Tabler's icons, by its name in the pack. */
export const tabler = (icon: string) => `${TABLER}${icon}`

/** Where the appliance serves the image uploaded as `hash`. */
export const uploadedImage = (hash: string) => `/api/v1/icons/${hash}`

/** The icon of the picker's tile that uploads an image of one's own. */
export const UPLOAD_ICON = tabler('photo-up')
