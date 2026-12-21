import { describe, expect, it } from 'vitest'
import type { Device } from './client'
import { followTo, followUrl, isAddress, tokenIn } from './handoff'

const device = (thisDevice: boolean, routerAddress?: string) =>
  ({ status: { this_device: thisDevice, moving: routerAddress ? { router_address: routerAddress, subnet: '198.51.100.0/24', by: '2030-01-07T12:02:30Z', overdue: false } : null } }) as unknown as Device

describe('a page that follows its device to the router’s address in its new subnet', () => {
  it('tells an address from a name', () => {
    expect(isAddress('192.0.2.1')).toBe(true)
    expect(isAddress('router.local')).toBe(false)
    expect(isAddress('router.home.arpa')).toBe(false)
    expect(isAddress('192.0.2.256')).toBe(false)
    expect(isAddress('192.0.2')).toBe(false)
  })
  it('follows only from an address, only its own device, and only somewhere else', () => {
    const moving = [device(false, '203.0.113.1'), device(true, '198.51.100.1')]
    expect(followTo('192.0.2.1', moving)).toBe('198.51.100.1')
    expect(followTo('router.local', moving)).toBeUndefined()
    expect(followTo('router.home.arpa', moving), 'a name the box answers in every subnet').toBeUndefined()
    expect(followTo('wrenway.local', moving)).toBeUndefined()
    expect(followTo('wrenway.home.arpa', moving)).toBeUndefined()
    expect(followTo('192.0.2.1', [device(true)])).toBeUndefined()
    expect(followTo('198.51.100.1', moving)).toBeUndefined()
    expect(followTo('192.0.2.1', undefined)).toBeUndefined()
  })
  it('carries the token in the fragment, which no request sends', () => {
    const url = followUrl('198.51.100.1', '', 'abc')
    expect(url).toBe('https://198.51.100.1/#handoff=abc')
    expect(followUrl('198.51.100.1', '8443', 'abc')).toBe('https://198.51.100.1:8443/#handoff=abc')
    expect(tokenIn(new URL(url).hash)).toBe('abc')
    expect(tokenIn('')).toBeUndefined()
    expect(tokenIn('#other=1')).toBeUndefined()
  })
})
