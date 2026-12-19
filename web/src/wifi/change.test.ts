import { describe, expect, it } from 'vitest'
import { needs, wifiChange } from './change'

const saved = { name: 'Attic Loft', password: 'our own words' }

describe('what a change of the Wi-Fi sends', () => {
  it('is nothing while the fields hold what is saved', () => {
    expect(wifiChange(saved, saved)).toBeNull()
  })

  it('is the name alone, trimmed, when only it changed', () => {
    expect(wifiChange(saved, { ...saved, name: '  Cellar ' })).toEqual({ name: 'Cellar' })
  })

  it('is nothing when the name differs only by spaces around it', () => {
    expect(wifiChange(saved, { ...saved, name: ' Attic Loft ' })).toBeNull()
  })

  it('is the password alone, kept as typed, spaces and all, when only it changed', () => {
    expect(wifiChange(saved, { ...saved, password: ' new words ' })).toEqual({ password: ' new words ' })
  })

  it('is both when both changed', () => {
    expect(wifiChange(saved, { name: 'Cellar', password: 'new words here' })).toEqual({ name: 'Cellar', password: 'new words here' })
  })

  it('sends an empty name as it is, for the appliance to refuse', () => {
    expect(wifiChange(saved, { ...saved, name: '   ' })).toEqual({ name: '' })
  })
})

describe('what a value the appliance refused needs', () => {
  it('is a name, one without tabs, or a shorter one', () => {
    expect(needs('name', '')).toBe('a name')
    expect(needs('name', 'x'.repeat(33))).toBe('a shorter name')
    expect(needs('name', 'Copper\tDen')).toBe('a name without tabs')
  })

  it('is the right length for a password, or plain characters', () => {
    expect(needs('password', 'short')).toBe('8 to 63 characters')
    expect(needs('password', 'x'.repeat(64))).toBe('8 to 63 characters')
    expect(needs('password', 'smörgåsbord')).toBe('letters without accents')
  })
})
