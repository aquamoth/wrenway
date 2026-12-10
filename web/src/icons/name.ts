// An icon's name, as a device's or an access group's spec keeps it (`spec.icon`, #223): a pack's
// prefix and an icon of that pack. So far there is one pack, Tabler Icons' outline set, bundled with
// the web UI (`tabler:device-laptop`). The core checks the same form (crates/core/src/state/icons.rs);
// which icons the pack has, only the web UI knows. Uploaded images (#225) will be one more prefix,
// `upload:` and the image's hash.

const TABLER = 'tabler:'
const WORDS = /^[a-z0-9]+(-[a-z0-9]+)*$/

/** What an icon's name points at, or `undefined` for a name of no form the web UI draws. */
export type Parsed = { pack: 'tabler'; icon: string }

export function parseIcon(name: string | null | undefined): Parsed | undefined {
  if (!name?.startsWith(TABLER)) return undefined
  const icon = name.slice(TABLER.length)
  return WORDS.test(icon) ? { pack: 'tabler', icon } : undefined
}

/** The name a spec keeps for one of Tabler's icons, by its name in the pack. */
export const tabler = (icon: string) => `${TABLER}${icon}`
