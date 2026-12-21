import { describe, expect, it } from 'vitest'
import type { Device } from '../api/client'
import { candidates, kept, mergeQuestion } from './sameMachine'

function device(id: string, name: string, firstSeen: string, group = 'untrusted'): Device {
  return {
    id,
    spec: { name, group, paused: false },
    status: { first_seen: firstSeen, hardware_addresses: [`02:00:00:00:00:0${id}`] },
  } as unknown as Device
}

const cable = device('1', 'Laptop', '2030-01-01T00:00:00Z', 'home')
const tablet = device('2', 'tablet', '2030-01-01T00:01:00Z')
const wifi = device('3', ' laptop', '2030-01-01T00:05:00Z')

describe('the devices Same machine as… offers', () => {
  it('leaves the device itself out and lists those with its name first', () => {
    expect(candidates([cable, tablet, wifi], wifi).map((d) => d.id)).toEqual(['1', '2'])
    expect(candidates([cable, tablet, wifi], cable).map((d) => d.id)).toEqual(['3', '2'])
  })
})

describe('the device that keeps its settings', () => {
  it('is the one the router knew first, whichever sheet it started from', () => {
    expect(kept(wifi, cable)).toBe(cable)
    expect(kept(cable, wifi)).toBe(cable)
  })

  it('is the one with the lower id when both were first seen at once', () => {
    const twin = device('10', 'laptop', '2030-01-01T00:00:00Z')
    expect(kept(twin, cable)).toBe(cable)
  })
})

describe('the question before a merge', () => {
  it('names the other device, and says which name and group the machine keeps', () => {
    const name = (id: string) => ({ home: 'Home', untrusted: 'Untrusted' })[id] ?? id
    expect(mergeQuestion(wifi, cable, name)).toEqual({ title: 'Same machine as Laptop?', text: 'It stays Laptop, in Home.' })
  })
})
