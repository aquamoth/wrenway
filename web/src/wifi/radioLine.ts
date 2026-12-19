// The one line an adopted access point's sheet says of the shared Wi-Fi on it (RadioStatus.tsx):
// running; being set on it, a task under way and never a warning; or why setting it failed, in the
// router's words.
import type { Schemas } from '../api/client'

export type RadioLine = { tone: 'running' | 'updating' | 'failed'; text: string }

export function radioLine(radio: Pick<Schemas['RadioStatus'], 'current' | 'failure'>): RadioLine {
  if (radio.current) return { tone: 'running', text: 'Shared Wi-Fi running.' }
  if (radio.failure) return { tone: 'failed', text: `Couldn't update the Wi-Fi: ${/[.!?]$/.test(radio.failure) ? radio.failure : `${radio.failure}.`}` }
  return { tone: 'updating', text: 'Updating the Wi-Fi…' }
}
