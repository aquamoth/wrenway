import { describe, expect, it } from 'vitest'
import type { Group } from '../api/client'
import { allowed, connecting, LAST_ROUTER, locked, may, reachOf, targets } from './connections'

const group = (id: string, reaches: string[] = [], management = false) => ({ id, spec: { reaches, internet: true, management } }) as unknown as Group
const GROUPS = [group('home', ['1', 'untrusted', 'visitors'], true), group('1'), group('visitors'), group('untrusted'), group('black_hole')]

describe('the grid of which group may connect to which', () => {
  it('has a column for every group but the Black hole, and rows for the internet and the router too', () => {
    expect(connecting(GROUPS).map((g) => g.id)).toEqual(['home', '1', 'visitors', 'untrusted'])
    expect(targets(GROUPS).map((t) => (t.kind === 'group' ? t.id : t.kind))).toEqual(['home', '1', 'visitors', 'untrusted', 'internet', 'router'])
  })

  it('works one way, and each group connects to itself', () => {
    const [home, things] = GROUPS
    expect(may('home', reachOf(home), { kind: 'group', id: '1' })).toBe(true)
    expect(may('1', reachOf(things), { kind: 'group', id: 'home' })).toBe(false)
    expect(may('1', reachOf(things), { kind: 'group', id: '1' })).toBe(true)
    expect(may('1', reachOf(things), { kind: 'internet' })).toBe(true)
    expect(may('1', reachOf(things), { kind: 'router' })).toBe(false)
  })

  it('changes one cell, and has the groups in the appliance’s order', () => {
    const reach = reachOf(GROUPS[0])
    const without = allowed(reach, { kind: 'group', id: '1' }, false)
    expect(without.reaches).toEqual(['untrusted', 'visitors'])
    expect(allowed(without, { kind: 'group', id: '1' }, true)).toEqual(reach)
    expect(allowed(reach, { kind: 'internet' }, false)).toEqual({ ...reach, internet: false })
    expect(allowed(reach, { kind: 'router' }, false)).toEqual({ ...reach, management: false })
  })

  it('locks a group’s own cell, and the router’s of the last group that reaches it', () => {
    expect(locked(GROUPS, '1', { kind: 'group', id: '1' })).toBe('Always on')
    expect(locked(GROUPS, '1', { kind: 'group', id: 'home' })).toBeUndefined()
    expect(locked(GROUPS, 'home', { kind: 'router' })).toBe(LAST_ROUTER)
    expect(locked(GROUPS, '1', { kind: 'router' })).toBeUndefined()
    expect(locked([...GROUPS, group('2', [], true)], 'home', { kind: 'router' })).toBeUndefined()
  })
})
