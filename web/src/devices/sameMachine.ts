// Same machine as… (#287): which devices the picker offers, in which order, and which of two the
// router keeps when they become one machine. The router decides that itself (the one it knew first);
// the page works it out the same way only to say so before the owner confirms.
import type { Device } from '../api/client'

/** Every device but `device`, those with its name first (ignoring case and spaces at the ends), each group in the order given. */
export function candidates(devices: Device[], device: Device): Device[] {
  const same = (d: Device) => d.spec.name.trim().toLowerCase() === device.spec.name.trim().toLowerCase()
  const others = devices.filter((d) => d.id !== device.id)
  return [...others.filter(same), ...others.filter((d) => !same(d))]
}

/** The device of the two that keeps its name, group, icon and settings: the one the router knew first (first seen earlier, then the lower id). */
export function kept(a: Device, b: Device): Device {
  const seen = (d: Device) => Date.parse(d.status.first_seen)
  if (seen(a) !== seen(b)) return seen(a) < seen(b) ? a : b
  return idOrder(a.id) <= idOrder(b.id) ? a : b
}

function idOrder(id: string): number {
  const n = Number(id)
  return Number.isInteger(n) ? n : Number.MAX_SAFE_INTEGER
}

/** What the confirmation dialog asks before `device` and `other` become one machine: which name and group it keeps. */
export function mergeQuestion(device: Device, other: Device, groupName: (id: string) => string): { title: string; text: string } {
  const machine = kept(device, other)
  return {
    title: `Same machine as ${other.spec.name}?`,
    text: `It stays ${machine.spec.name}, in ${groupName(machine.spec.group)}.`,
  }
}
