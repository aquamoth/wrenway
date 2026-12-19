import { describe, expect, it } from 'vitest'
import { builtInLine, radioLine } from './radioLine'

describe('the line an access point says of its Wi-Fi', () => {
  it('is running once the shared Wi-Fi is set on it', () => {
    expect(radioLine({ current: true })).toEqual({ tone: 'running', text: 'Shared Wi-Fi running.' })
  })

  it('is a task under way while it is being set, not a warning', () => {
    expect(radioLine({ current: false })).toEqual({ tone: 'updating', text: 'Updating the Wi-Fi…' })
  })

  it('says why, as a sentence, once setting it failed', () => {
    expect(radioLine({ current: false, failure: 'it took too long' })).toEqual({ tone: 'failed', text: "Couldn't update the Wi-Fi: it took too long." })
    expect(radioLine({ current: false, failure: 'It refused.' }).text).toBe("Couldn't update the Wi-Fi: It refused.")
  })
})

describe('the line the router says of its built-in Wi-Fi', () => {
  it('says a capable radio shares one network across groups, as before', () => {
    expect(builtInLine({ one_network: false, fast_handover: true })).toBe('Built-in Wi-Fi shares one network across groups.')
    expect(builtInLine(null)).toBe('Built-in Wi-Fi shares one network across groups.')
  })

  it('says a radio that serves one network serves only that one, and what it has no fast roaming for', () => {
    expect(builtInLine({ one_network: true, fast_handover: false })).toBe('Built-in Wi-Fi serves only one network, shared across groups, without fast roaming.')
    expect(builtInLine({ one_network: true, fast_handover: true })).toBe('Built-in Wi-Fi serves only one network, shared across groups.')
    expect(builtInLine({ one_network: false, fast_handover: false })).toBe('Built-in Wi-Fi shares one network across groups, without fast roaming.')
  })
})
