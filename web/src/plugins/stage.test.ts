import { describe, expect, it } from 'vitest'
import type { Plugin } from '../api/client'
import { filtersOf, isWithoutList, listLine, mainAction, noOffers, rowLine, ruledOutLine, sections, stateLine, versionLine } from './stage'

type Status = Plugin['status']

/** Version 1.1.0 of the example, installed and well, but for what `status` says. */
const plugin = (status: Partial<Status> = {}, installed = true): Plugin => ({
  id: 'example',
  spec: { installed, settings: {} },
  status: {
    name: 'Example',
    summary: 'Says hello.',
    stage: 'running',
    waits_for: null,
    version: '1.1.0',
    to: null,
    percent: null,
    update: null,
    failed: null,
    undone: null,
    ruled_out: null,
    says: null,
    filter: null,
    withdrawn: false,
    version_withdrawn: false,
    successor: null,
    settings: [],
    ...status,
  },
})
const says = (health: 'well' | 'attention' | 'problem', text: string | null) => plugin({ says: { health, text, link: null, steps: [] } })
const onOffer = (status: Partial<Status> = {}) => plugin({ stage: 'on_offer', version: null, ...status }, false)
type Filter = NonNullable<Status['filter']>
const filters = (stage: Filter['stage'], status: Partial<Status> = {}): Plugin =>
  plugin({ ...says('well', 'On for Kids').status, filter: { stage, groups: stage === 'off' ? [] : ['kids'], names: 1234, fetched: '2030-01-07T03:00:00Z' }, ...status })

describe('stateLine', () => {
  it('has a line for each stage', () => {
    const line = (status: Partial<Status>) => stateLine(plugin(status))
    expect(stateLine(onOffer())).toEqual({ tone: 'plain', text: 'Not installed' })
    expect(line({ stage: 'installing', percent: 40 })).toEqual({ tone: 'busy', text: 'Installing…' })
    expect(line({ stage: 'updating', to: '1.2.0', percent: 40 })).toEqual({ tone: 'busy', text: 'Updating to 1.2.0…' })
    expect(line({ stage: 'starting' })).toEqual({ tone: 'busy', text: 'Starting…' })
    expect(line({ stage: 'not_working' })).toEqual({ tone: 'bad', text: 'Not working' })
    expect(line({ stage: 'withdrawn' })).toEqual({ tone: 'bad', text: 'No longer available' })
    expect(line({ stage: 'other_hardware' })).toEqual({ tone: 'bad', text: 'Not for this router' })
    expect(line({ stage: 'needs_memory', ruled_out: 'Needs 40 MB more memory.' })).toEqual({ tone: 'attention', text: 'Needs 40 MB more memory.' })
    expect(line({ stage: 'needs_newer_wrenway' })).toEqual({ tone: 'attention', text: 'Needs a newer Wrenway' })
    expect(line({ stage: 'refused' })).toEqual({ tone: 'bad', text: "The file couldn't be used" })
    expect(line({ stage: 'disk_full' })).toEqual({ tone: 'bad', text: 'The disk is full' })
  })

  it('says what the plugin says of itself, in the colour of how it is', () => {
    expect(stateLine(says('well', 'Connected'))).toEqual({ tone: 'good', text: 'Connected' })
    expect(stateLine(says('attention', 'Waiting for you to sign in'))).toEqual({ tone: 'attention', text: 'Waiting for you to sign in' })
    expect(stateLine(says('problem', 'The key has expired'))).toEqual({ tone: 'bad', text: 'The key has expired' })
    expect(stateLine(says('well', null)), 'one that says nothing').toEqual({ tone: 'good', text: 'Running' })
  })

  it('says what it waits for in place of what it is at', () => {
    const waits = (waits_for: Status['waits_for'], stage: Status['stage'] = 'waiting') => stateLine(plugin({ stage, waits_for }))
    expect(waits('internet')).toEqual({ tone: 'attention', text: 'Waiting to be fetched' })
    expect(waits('room', 'updating')).toEqual({ tone: 'bad', text: 'The disk is full' })
    expect(waits('wrenway_trial').text).toBe("Waiting for Wrenway's trial to end")
    expect(waits('hardware', 'starting').text, 'the box itself is only starting').toBe('Starting…')
  })
})

describe('a filter', () => {
  it('has the router’s word on what doesn’t hold yet win over the plugin’s', () => {
    expect(stateLine(filters('on'))).toEqual({ tone: 'good', text: 'On for Kids' })
    expect(stateLine(filters('fetching'))).toEqual({ tone: 'busy', text: 'Fetching the list…' })
    expect(stateLine(filters('not_fetched'))).toEqual({ tone: 'attention', text: "The list couldn't be fetched" })
    expect(stateLine(filters('not_taken'))).toEqual({ tone: 'bad', text: "The list couldn't be used" })
    expect(stateLine(filters('taking_effect'))).toEqual({ tone: 'busy', text: 'Taking effect…' })
    expect(stateLine(filters('fetching', { stage: 'not_working' })).text).toBe('Not working')
    expect(stateLine(filters('off', { says: { health: 'attention', text: 'Choose the access groups', link: null, steps: [] } })).text).toBe('Choose the access groups')
  })

  it('tells its list while it holds, whether the plugin runs or not', () => {
    expect(listLine(filters('on'))).toMatch(/^1.234 sites, .*2030/)
    expect(listLine(filters('on', { stage: 'not_working' }))).not.toBeNull()
    expect(listLine(filters('fetching'))).toBeNull()
    expect(listLine(filters('off'))).toBeNull()
    expect(listLine(plugin())).toBeNull()
  })

  it('is on the page of each group it is for', () => {
    const all = [plugin(), filters('not_fetched')]
    expect(filtersOf(all, 'kids').map(({ trouble }) => trouble?.text)).toEqual(["The list couldn't be fetched"])
    expect(filtersOf([filters('on')], 'kids')[0]?.trouble).toBeNull()
    expect(filtersOf(all, 'home')).toEqual([])
  })
})

describe('versionLine', () => {
  it('is the version here, with what is wrong with it', () => {
    expect(versionLine(onOffer({ to: '1.1.0' })), 'what Install brings').toEqual({ tone: 'plain', text: '1.1.0' })
    expect(versionLine(onOffer()).text).toBe('—')
    expect(versionLine(plugin())).toEqual({ tone: 'plain', text: '1.1.0' })
    expect(versionLine(plugin({ failed: '1.2.0' }))).toEqual({ tone: 'attention', text: "1.2.0 didn't work. 1.1.0 runs." })
    expect(versionLine(plugin({ failed: '1.2.0', stage: 'not_working' })).text, 'it doesn’t run').toBe('1.1.0')
    expect(versionLine(plugin({ version_withdrawn: true }))).toEqual({ tone: 'attention', text: '1.1.0 was withdrawn' })
    expect(versionLine(plugin({ withdrawn: true }))).toEqual({ tone: 'attention', text: '1.1.0, no longer updated' })
  })

  it('says why the last update never ran', () => {
    const line = (why: 'not_fetched' | 'no_room' | 'not_usable') => versionLine(plugin({ update: '1.2.0', undone: { version: '1.2.0', why } }))
    expect(line('not_fetched')).toEqual({ tone: 'attention', text: "1.2.0 couldn't be fetched. 1.1.0 runs." })
    expect(line('no_room').text).toBe('There was no room for 1.2.0. 1.1.0 runs.')
    expect(line('not_usable').text).toBe("1.2.0 couldn't be used. 1.1.0 runs.")
  })
})

describe('rowLine', () => {
  it('says what one that isn’t installed does, or why it can’t be', () => {
    expect(rowLine(onOffer())).toEqual({ tone: 'plain', text: 'Says hello.' })
    expect(rowLine(onOffer({ ruled_out: 'Needs 40 MB more memory.' }))).toEqual({ tone: 'attention', text: 'Needs 40 MB more memory.' })
    expect(rowLine(onOffer({ stage: 'needs_newer_wrenway' })).text).toBe('Needs a newer Wrenway')
  })

  it('says how far the router is with it', () => {
    expect(rowLine(plugin({ stage: 'installing', percent: 40 })).text).toBe('Installing 40%')
    expect(rowLine(plugin({ stage: 'updating', to: '1.2.0', percent: 65 })).text).toBe('Updating 65%')
    expect(rowLine(plugin({ stage: 'updating', to: '1.2.0', percent: 0, waits_for: 'room' })).text).toBe('The disk is full')
  })

  it('has trouble win over an update, and both over what a plugin that is well says', () => {
    expect(rowLine(plugin({ update: '1.2.0', stage: 'not_working' })).text).toBe('Not working')
    expect(rowLine(plugin({ update: '1.2.0' })).text).toBe('Update available')
    expect(rowLine(plugin({ update: '1.2.0', version_withdrawn: true })).text).toBe('1.1.0 was withdrawn')
    expect(rowLine(plugin({ withdrawn: true })).text).toBe('No longer updated')
    expect(rowLine(plugin({ failed: '1.2.0' }))).toEqual({ tone: 'plain', text: "1.2.0 didn't work" })
    expect(rowLine(plugin({ failed: '1.2.0', update: '1.2.1' })).text).toBe('Update available')
    expect(rowLine(says('well', 'Connected')).text).toBe('Connected')
  })
})

describe('mainAction', () => {
  it('installs one on offer that fits, and updates one that has an update', () => {
    expect(mainAction(onOffer())).toEqual({ kind: 'install', label: 'Install' })
    expect(mainAction(onOffer({ stage: 'needs_newer_wrenway' }))).toBeNull()
    expect(mainAction(plugin({ update: '1.2.0' }))).toEqual({ kind: 'update', label: 'Update to 1.2.0' })
    expect(mainAction(plugin())).toBeNull()
  })

  it('tries a file that couldn’t be used again', () => {
    expect(mainAction(plugin({ stage: 'refused', version: null }))).toEqual({ kind: 'install', label: 'Try again' })
  })

  it('says why it is ruled out, unless the state says so', () => {
    expect(ruledOutLine(onOffer({ ruled_out: 'Not now.' }))).toBe('Not now.')
    expect(ruledOutLine(plugin({ stage: 'disk_full', update: '1.2.0', ruled_out: 'Not now.' }))).toBeNull()
    expect(ruledOutLine(plugin({ stage: 'needs_memory', ruled_out: 'Needs 40 MB more memory.' }))).toBeNull()
    expect(ruledOutLine(plugin())).toBeNull()
  })
})

describe('the list', () => {
  it('has the installed ones apart, each part by name', () => {
    const named = (id: string, name: string, installed: boolean): Plugin => ({ ...plugin({ name }, installed), id })
    const { installed, onOffer } = sections([named('b', 'Beta', true), named('d', 'Delta', false), named('a', 'Alpha', true), named('c', 'Gamma', false)])
    expect(installed.map((p) => p.id)).toEqual(['a', 'b'])
    expect(onOffer.map((p) => p.id)).toEqual(['d', 'c'])
  })

  it('says why none is on offer', () => {
    expect(noOffers(undefined, false)?.text).toBe('Fetching the list…')
    expect(noOffers('checking', false)?.text).toBe('Fetching the list…')
    expect(noOffers('unreachable', false)?.text).toBe("The list couldn't be fetched")
    expect(noOffers('unusable', false)?.text).toBe("The list couldn't be used")
    expect(noOffers('needs_newer_wrenway', false)?.text).toBe('Needs a newer Wrenway')
    expect(noOffers('known', false)?.text).toBe('No plugins on offer.')
    expect(noOffers('unreachable', true)?.text).toBe("The list couldn't be fetched")
    expect(noOffers('known', true), 'the installed ones are all there is').toBeNull()
    expect(noOffers('checking', true), 'they may be, and nothing moves').toBeNull()
    expect((['unasked', 'checking', 'known', undefined] as const).some(isWithoutList), 'none of these is trouble').toBe(false)
  })
})
