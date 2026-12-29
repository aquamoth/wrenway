import { describe, expect, it } from 'vitest'
import type { Device, ReservedAddress } from '../api/client'
import { choices, inSubnet } from './reserved'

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
