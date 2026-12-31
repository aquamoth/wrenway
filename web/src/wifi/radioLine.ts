// The one line an adopted access point's sheet says of the shared Wi-Fi on it (RadioStatus.tsx):
// running; being set on it, a task under way and never a warning; or why setting it failed, in the
// router's words.
import type { Schemas } from '../api/client'

export type RadioLine = { tone: 'running' | 'updating' | 'failed'; text: string }

/**
 * The one line the router's card says of its built-in Wi-Fi: what its radio does and doesn't do (#273).
 * Each network of it is shared across groups; a radio that serves one network serves only that one.
 */
export function builtInLine(radio: Pick<Schemas['BuiltInRadio'], 'one_network' | 'fast_handover'> | null | undefined): string {
  const network = radio?.one_network ? 'serves only one network, shared across groups' : 'shares one network across groups'
  return `Built-in Wi-Fi ${network}${radio && !radio.fast_handover ? ', without fast roaming' : ''}.`
}

/** What the router's page and the Wi-Fi's say on a box whose Wi-Fi card can't serve a Wi-Fi (#504). */
export const UNUSABLE = "This router's Wi-Fi card can't serve a Wi-Fi. Use an access point."

export function radioLine(radio: Pick<Schemas['RadioStatus'], 'current' | 'failure'>): RadioLine {
  if (radio.current) return { tone: 'running', text: 'Shared Wi-Fi running.' }
  if (radio.failure) return { tone: 'failed', text: `Couldn't update the Wi-Fi: ${/[.!?]$/.test(radio.failure) ? radio.failure : `${radio.failure}.`}` }
  return { tone: 'updating', text: 'Updating the Wi-Fi…' }
}
