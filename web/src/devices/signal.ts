// A Wi-Fi signal in words and bars (plain logic, no drawing), as the prototype settled (#140): four
// bars from -55 dBm up, three from -65, two from -75, one below.

/** How many of four bars a signal of `dbm` fills. */
export function bars(dbm: number): 1 | 2 | 3 | 4 {
  return dbm >= -55 ? 4 : dbm >= -65 ? 3 : dbm >= -75 ? 2 : 1
}

/** A signal as people read it: `−62 dBm`, with a real minus sign. */
export function dbmText(dbm: number): string {
  return `${dbm < 0 ? '−' : ''}${Math.abs(dbm)} dBm`
}

/** The colour of a signal's filled bars: green from three bars, amber at two, red at one (the map's badge, a sheet's row). */
export const BAR_COLOUR = { 4: '#059669', 3: '#059669', 2: '#d97706', 1: '#dc2626' } as const
