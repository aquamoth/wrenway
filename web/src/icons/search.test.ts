import { describe, expect, it } from 'vitest'
import { BUCKETS, bucketOf } from './bucket'
import { search, type Entry } from './search'

const CATALOG: Entry[] = [
  ['device-laptop', 'workstation mac notebook portable Devices'],
  ['device-laptop-off', 'workstation mac notebook portable Devices'],
  ['laptop-bolt', 'electric charge Electrical'],
  ['device-desktop', 'computer monitor screen Devices'],
  ['printer', 'fax office device Devices'],
  ['home', 'house dashboard living building Buildings'],
]

describe('the icon picker’s search', () => {
  it('finds an icon by its name, the name itself first, then names that start with what was typed', () => {
    expect(search(CATALOG, 'device-laptop', 10).names).toEqual(['device-laptop', 'device-laptop-off'])
    expect(search(CATALOG, 'laptop', 10).names).toEqual(['laptop-bolt', 'device-laptop', 'device-laptop-off'])
  })

  it('finds an icon by Tabler’s tags and category, after those whose names match', () => {
    expect(search(CATALOG, 'computer', 10).names).toEqual(['device-desktop'])
    expect(search(CATALOG, 'house', 10).names).toEqual(['home'])
    expect(search(CATALOG, 'dev', 10).names).toEqual(['device-laptop', 'device-desktop', 'device-laptop-off', 'printer'])
  })

  it('needs every word typed, in any case, and says how many matched beyond the limit', () => {
    expect(search(CATALOG, 'Laptop  OFF', 10).names).toEqual(['device-laptop-off'])
    expect(search(CATALOG, 'device', 2)).toEqual({ names: ['device-laptop', 'device-desktop'], total: 4 })
    expect(search(CATALOG, '   ', 10)).toEqual({ names: [], total: 0 })
  })
})

describe('the chunk an icon’s shape is in', () => {
  it('is one of the chunks, the same each time, and names spread over all of them', () => {
    expect(bucketOf('device-laptop')).toBe(bucketOf('device-laptop'))
    const used = new Set(Array.from({ length: 500 }, (_, i) => bucketOf(`icon-${i}`)))
    expect([...used].every((n) => Number.isInteger(n) && n >= 0 && n < BUCKETS)).toBe(true)
    expect(used.size).toBe(BUCKETS)
  })
})
