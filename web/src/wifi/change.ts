// A change of the household's Wi-Fi, from the fields that edit it: what it sends, and what a value the
// appliance refused needs, in the words of a button ("Next · needs a shorter name"). The appliance
// decides what it takes (`WifiSpecPatch::apply_to` in crates/core/src/state/wifi.rs); these only say
// what it refused in the owner's words.
import { MAX_WIFI_PASSWORD, MIN_WIFI_PASSWORD, type Schemas } from '../api/client'

/** A field the owner types: the name or the password. */
export type WifiField = Exclude<keyof Schemas['WifiSpecPatch'], 'country' | 'on_screen' | 'on_router'>

/**
 * What a change from `saved` to what the fields hold sends: each field that differs, the name trimmed,
 * as the appliance keeps it, and the password as typed; `null` when nothing differs.
 */
export function wifiChange(saved: Schemas['WifiSpec'], fields: Schemas['WifiSpec']): Schemas['WifiSpecPatch'] | null {
  const patch: Schemas['WifiSpecPatch'] = {}
  const name = fields.name.trim()
  if (name !== saved.name) patch.name = name
  if (fields.password !== saved.password) patch.password = fields.password
  return Object.keys(patch).length > 0 ? patch : null
}

/**
 * What a value of `field` the appliance refused needs: a name, one without tabs (an access point's
 * CLI takes it as the rest of a line), or a shorter one; a password of the right length, or plain
 * characters.
 */
export function needs(field: WifiField, value: string): string {
  if (field === 'name') {
    if (!value.trim()) return 'a name'
    return /\p{Cc}/u.test(value) ? 'a name without tabs' : 'a shorter name'
  }
  const length = value.length
  return length < MIN_WIFI_PASSWORD || length > MAX_WIFI_PASSWORD ? `${MIN_WIFI_PASSWORD} to ${MAX_WIFI_PASSWORD} characters` : 'letters without accents'
}
