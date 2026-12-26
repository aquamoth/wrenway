import { expect, test } from 'vitest'
import { byRegion } from './timeZone'

test('time zones are listed by the part of the world they are in, and those of none last', () => {
  expect(byRegion(['UTC', 'America/Argentina/Buenos_Aires', 'America/New_York', 'Europe/Paris'])).toEqual([
    {
      region: 'America',
      zones: [
        { name: 'America/Argentina/Buenos_Aires', place: 'Argentina/Buenos Aires' },
        { name: 'America/New_York', place: 'New York' },
      ],
    },
    { region: 'Europe', zones: [{ name: 'Europe/Paris', place: 'Paris' }] },
    { region: '', zones: [{ name: 'UTC', place: 'UTC' }] },
  ])
})
