import { describe, expect, it } from 'vitest'
import type { Wan } from '../api/client'
import { down, GREY, internetState, markOf, mobileBroken, online, phoneState, reached, trouble, unconnected, type Phone } from './internet'

const phone = (more: Partial<Phone> = {}): Phone => ({ id: 'EXAMPLE0001', name: 'Pixel 7a', sharing: false, in_use: false, internet: false, lease: null, ...more })
const used = phone({ sharing: true, in_use: true, internet: true })

/** The internet on port 1: with a cable that has internet or none, or no cable, and these phones. */
function wan(cable: 'works' | 'fails' | 'none', mobile: Phone[] = [], spec: Partial<Wan['spec']> = {}): Wan {
  return {
    id: '1',
    spec: { port: 1, mobile: true, end_mobile_after: 'one_minute', ...spec },
    status: { checking: false, lease: cable === 'none' ? null : { address: '198.51.100.102', gateway: null }, internet: cable === 'works', ports: [1, 2], other_routers: [], held_addresses: [], vlan_servers: [], mobile },
  }
}
const modem = { port: null, mobile: true }

describe('the internet, over the cable or a phone', () => {
  it('is no trouble while the cable has it, whatever a phone does', () => {
    for (const w of [wan('works'), wan('works', [phone()]), wan('works', [phone({ sharing: true })])]) {
      expect([online(w), down(w), trouble(w)]).toEqual([true, false, undefined])
      expect(internetState(w).text).toBe('Port 1 · Connected')
    }
  })

  it('is down but there while a phone has it instead', () => {
    const w = wan('fails', [used])
    expect([online(w), down(w), trouble(w)]).toEqual([true, true, 'Using Pixel 7a until it is back'])
    expect(internetState(w).text).toBe('Pixel 7a · Connected')
  })

  it('says what to do while there is none', () => {
    expect(trouble(wan('none'))).toBe('Plug the internet cable into port 1')
    expect(trouble(wan('fails', [phone()]))).toBe('Turn on USB tethering on Pixel 7a')
    expect(trouble(wan('fails', [phone({ sharing: true, in_use: true })]))).toBe('Check the mobile data on Pixel 7a')
  })

  it('over mobile internet alone is down only while that has none', () => {
    expect(down(wan('none', [used], modem))).toBe(false)
    expect(trouble(wan('none', [], modem))).toBe('Plug in the mobile modem')
    expect(trouble(wan('none', [phone()], modem))).toBe('Turn on USB tethering on Pixel 7a')
  })

  it('is no trouble in a home that goes without', () => {
    const offline = { port: null, mobile: false }
    for (const w of [wan('none', [], offline), wan('none', [phone({ sharing: true })], offline)]) {
      expect([online(w), down(w), reached(w), trouble(w)]).toEqual([false, false, undefined, undefined])
      expect(internetState(w)).toEqual({ text: 'No internet connection chosen', color: GREY })
    }
    expect(phoneState(wan('none', [phone()], offline), phone())).toEqual({ text: 'Not sharing', color: GREY })
  })

  it('isn’t known to be down while the router checks, or knows no internet port', () => {
    const w = wan('none')
    expect(down({ ...w, status: { ...w.status, checking: true } })).toBe(false)
    expect(down(wan('none', [], { port: null, mobile: null }))).toBe(false)
  })
})

describe('the internet connections', () => {
  const waiting = phone({ sharing: true })

  it('are numbered in the order they are used, once there are several', () => {
    expect(markOf(wan('works'))).toEqual({ inUse: true, broken: false, number: undefined })
    expect(markOf(wan('works', [waiting]))).toEqual({ inUse: true, broken: false, number: 1 })
    expect(markOf(wan('works', [waiting]), waiting)).toEqual({ inUse: false, broken: false, number: 2 })
  })

  it('keep their numbers while another is in use', () => {
    const w = wan('fails', [used])
    expect([markOf(w), markOf(w, used)]).toEqual([{ inUse: false, broken: true, number: 1 }, { inUse: true, broken: false, number: 2 }])
  })

  it('are broken where they should have internet and have none', () => {
    const dead = phone({ sharing: true, in_use: true })
    expect(markOf(wan('fails', [dead]), dead)).toEqual({ inUse: false, broken: true, number: 2 })
    expect([wan('fails'), wan('fails', [dead]), wan('fails', [used]), wan('works', [waiting])].map(mobileBroken)).toEqual([false, true, false, false])
    expect([wan('none', [], modem), wan('none', [used], modem)].map(mobileBroken), 'mobile internet alone').toEqual([true, false])
  })

  it('are none where neither a port nor mobile internet is on', () => {
    expect([{ port: null, mobile: false }, { port: null, mobile: null }, modem, {}].map((spec) => unconnected(wan('none', [], spec)))).toEqual([true, true, false, false])
  })

  it('leave out a phone that doesn’t share its internet, and the cable of a home without one', () => {
    expect(markOf(wan('works', [phone()]), phone())).toBeUndefined()
    expect(markOf(wan('none', [used], modem))).toBeUndefined()
    expect(markOf(wan('none', [used], modem), used)).toEqual({ inUse: true, broken: false, number: undefined })
  })
})

describe('a phone', () => {
  it('that doesn’t share its internet is a problem only while the home has none', () => {
    expect(phoneState(wan('works', [phone()]), phone())).not.toHaveProperty('hint')
    expect(phoneState(wan('fails', [phone()]), phone())).toMatchObject({ text: 'Not sharing', hint: 'Turn on USB tethering on Pixel 7a' })
    expect(phoneState(wan('fails', [used, phone({ id: 'EXAMPLE0002' })]), phone({ id: 'EXAMPLE0002' })).hint, 'another is in use').toBeUndefined()
  })

  it('isn’t used while mobile internet is off, and the way to use it is told once there is no internet', () => {
    const [sharing, off] = [phone({ sharing: true }), { mobile: false }]
    expect(phoneState(wan('works', [sharing], off), sharing)).toEqual({ text: 'Not used', color: GREY })
    expect(markOf(wan('works', [sharing], off), sharing)).toBeUndefined()
    expect(phoneState(wan('fails', [sharing], off), sharing)).toMatchObject({ text: 'Not used', hint: 'Choose Mobile to use Pixel 7a' })
    expect(trouble(wan('fails', [sharing], off))).toBe('Choose Mobile to use Pixel 7a')
    expect(trouble(wan('none', [phone()], off))).toBe('Plug the internet cable into port 1')
  })

  it('waits while the cable works, and is in use otherwise', () => {
    const waiting = phone({ sharing: true })
    expect(phoneState(wan('works', [waiting]), waiting)).toEqual({ text: 'Waiting', color: GREY })
    expect(phoneState(wan('fails', [used]), used)).not.toHaveProperty('hint')
  })
})
