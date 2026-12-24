// Which unit traffic is shown in (#341): megabits a second, as link speeds are, or megabytes a second,
// which many people read more easily. Each device keeps its own choice, as its browser keeps it; the
// router keeps none. Link speeds ("1 Gbit/s") are always in bits, as every switch and NIC says them.
import { useSyncExternalStore } from 'react'

export type TrafficUnit = 'Mbit/s' | 'MB/s'
export const TRAFFIC_UNITS: readonly TrafficUnit[] = ['Mbit/s', 'MB/s']

const KEY = 'wrenway.trafficUnit'
const listeners = new Set<() => void>()

function read(): TrafficUnit {
  try {
    return localStorage.getItem(KEY) === 'MB/s' ? 'MB/s' : 'Mbit/s'
  } catch {
    return 'Mbit/s'
  }
}

function subscribe(changed: () => void) {
  listeners.add(changed)
  window.addEventListener('storage', changed)
  return () => {
    listeners.delete(changed)
    window.removeEventListener('storage', changed)
  }
}

export function useTrafficUnit(): TrafficUnit {
  return useSyncExternalStore(subscribe, read, () => 'Mbit/s')
}

export function setTrafficUnit(unit: TrafficUnit) {
  try {
    localStorage.setItem(KEY, unit)
  } catch {
    // A browser that keeps nothing shows Mbit/s.
  }
  listeners.forEach((changed) => changed())
}

/** How many bits a second make one of `unit`. */
export const BITS_IN: Record<TrafficUnit, number> = { 'Mbit/s': 1e6, 'MB/s': 8e6 }

/** A speed in Mbit/s or MB/s, without the unit, as precise as it is small: "0", "<0.01", "0.03", "4.6", "37". */
export function speedIn(bps: number, unit: TrafficUnit): string {
  const value = bps / BITS_IN[unit]
  if (value === 0) return '0'
  if (value < 0.01) return '<0.01'
  if (value < 1) return String(Math.round(value * 100) / 100)
  if (value < 10) return String(Math.round(value * 10) / 10)
  return String(Math.round(value))
}
