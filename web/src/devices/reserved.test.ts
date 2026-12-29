import { describe, expect, it } from 'vitest'
import type { Device, ReservedAddress } from '../api/client'
import { choices, inSubnet, networkPart, whole } from './reserved'

const device = (name: string, ...hardware_addresses: string[]) => ({ id: name, spec: { name }, status: { hardware_addresses } }) as unknown as Device
const reserved = (id: string) => ({ id }) as unknown as ReservedAddress

describe('the devices an address may be reserved for', () => {
  it('are those without one, by name', () => {
    const devices = [device('tablet', 'a'), device('camera', 'b'), device('printer', 'c')]
    expect(choices(devices, [reserved('c')]).map((c) => [c.label, c.hardware_address])).toEqual([['camera', 'b'], ['tablet', 'a']])
  })

  it('are told apart by hardware address where a name says two', () => {
    const devices = [device('laptop', 'a', 'b'), device('tv', 'c')]
    expect(choices(devices, []).map((c) => c.label)).toEqual(['laptop (a)', 'laptop (b)', 'tv'])
    expect(choices(devices, [reserved('a')]).map((c) => c.label)).toEqual(['laptop', 'tv'])
  })
})

describe('an address', () => {
  it('is in a subnet by as many bits as its prefix says', () => {
    expect(['192.168.42.200', '192.168.43.2'].map((ip) => inSubnet(ip, '192.168.42.0/24'))).toEqual([true, false])
    expect(['10.0.5.130', '10.0.5.120'].map((ip) => inSubnet(ip, '10.0.5.128/25'))).toEqual([true, false])
  })
})

describe('the part of an address that is typed', () => {
  it('comes after the whole numbers that are the network’s', () => {
    expect(['192.168.42.0/24', '10.0.5.128/25', '10.20.0.0/16', '10.20.16.0/20'].map(networkPart)).toEqual(['192.168.42.', '10.0.5.', '10.20.', '10.20.'])
    expect(whole('20', '192.168.42.0/24')).toBe('192.168.42.20')
    expect(whole('4.20', '10.20.0.0/16')).toBe('10.20.4.20')
  })

  it('may be a whole address, as when one is pasted', () => {
    expect(whole('192.168.42.20', '192.168.42.0/24')).toBe('192.168.42.20')
  })
})
