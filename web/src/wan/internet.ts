// What the web UI says of the home's internet (plain logic, no React): over the internet cable, or
// over a phone on the router's USB (#507), and what the owner can do about it when something is wrong.
import type { Wan } from '../api/client'

/** A phone plugged into the router's USB, whose mobile internet the home can use. */
export type Phone = Wan['status']['mobile'][number]

export const PHONE_ICON = 'tabler:device-mobile'
/** Mobile internet, of whatever generation: the bars of a mobile signal. */
export const MOBILE_ICON = 'tabler:antenna-bars-5'
export const INTERNET_ICON = 'tabler:world'
export const USB_ICON = 'tabler:usb'

/** What a row or a sheet shows: its state in a few words, in the colour of that state, and what the
 *  owner can do about it when something is wrong. */
export type InternetState = { text: string; color: string; hint?: string }

/** The neutral colour of a row that claims nothing: still checking, or nothing to check. */
export const GREY = 'text-slate-500'
const AMBER = 'text-amber-700'
const GREEN = 'text-emerald-700'

/** The phone the home's internet goes over now, if it does. */
export const phoneInUse = (wan: Wan): Phone | undefined => wan.status.mobile.find((p) => p.in_use)

const cableWorks = ({ status }: Wan) => !!status.lease && status.internet

/** Whether the home has internet, over the cable or a phone. */
export const online = (wan: Wan): boolean => !wan.status.checking && (cableWorks(wan) || !!phoneInUse(wan)?.internet)

/** Whether the home has no internet connection: neither a port nor mobile internet is on, on purpose (`offline`) or because nobody chose yet. */
export const unconnected = ({ spec, status }: Wan): boolean => !status.checking && spec.port == null && !spec.mobile

/** Whether the home goes without internet on purpose: neither a port nor mobile internet is on. */
export const offline = ({ spec }: Wan): boolean => spec.port == null && spec.mobile === false

/** One of the home's internet connections: the cable in the internet port, or a phone that shares its internet. */
export type Connection = { phone?: Phone; inUse: boolean; broken: boolean }

/** The home's internet connections, in the order it uses them: the one the owner chose, then those that stand in for it. */
export function connections(wan: Wan): Connection[] {
  const phones = wan.status.mobile.filter((p) => p.sharing && wan.spec.mobile !== false).map((phone) => ({ phone, inUse: phone.in_use && phone.internet, broken: phone.in_use && !phone.internet }))
  const cable = wan.spec.port != null ? [{ inUse: cableWorks(wan) && !phoneInUse(wan), broken: down(wan) }] : []
  return [...cable, ...phones]
}

/** A connection as it is marked: whether it is the one in use, or should be and has no internet, and its number in the order once there are several. */
export type Marked = { inUse: boolean; broken: boolean; number?: number }

/** How a connection is marked; `undefined` for a phone that is none. Without a `phone` it is the cable's. */
export function markOf(wan: Wan, phone?: Phone): Marked | undefined {
  const all = connections(wan)
  const i = all.findIndex((c) => c.phone?.id === phone?.id)
  return i < 0 ? undefined : { inUse: all[i].inUse, broken: all[i].broken, number: all.length > 1 ? i + 1 : undefined }
}

/** Whether mobile internet, on, should have internet and has none: by the phone in use, or for want of one in a home without an internet cable. */
export function mobileBroken(wan: Wan): boolean {
  const used = phoneInUse(wan)
  return used ? !used.internet : wan.spec.port == null && down(wan)
}

/** The phone that is the Internet itself in a home on mobile internet alone: the one in use, else the first that shares its internet. */
export const onlyPhone = (wan: Wan): Phone | undefined => (wan.spec.port == null && wan.spec.mobile ? (phoneInUse(wan) ?? wan.status.mobile.find((p) => p.sharing)) : undefined)

/** Whether the internet port, or mobile internet in its place, has no internet: with a port, the home may be online over a phone meanwhile. Not while no port is known, or the home goes without on purpose: there is none to be down. */
export function down(wan: Wan): boolean {
  if (wan.status.checking) return false
  return wan.spec.port != null ? !cableWorks(wan) : !!wan.spec.mobile && !online(wan)
}

/** Whether the internet the owner chose is there; `undefined` while nobody can tell, or the home goes without on purpose. */
export function reached(wan: Wan): boolean | undefined {
  if (wan.status.checking || offline(wan)) return undefined
  return online(wan) && !down(wan)
}

/** What to do on a phone that is plugged in but doesn't share its internet. */
const turnOn = (phone: Phone) => `Turn on USB tethering on ${phone.name}`

/** What to do on one that does, while mobile internet is off. */
const choose = (phone: Phone) => `Choose Mobile to use ${phone.name}`

/** The internet in one line, as setup's check and the Internet's sheet have it. */
export function internetState(wan: Wan): InternetState {
  if (wan.status.checking) return { text: 'Checking…', color: GREY }
  const used = phoneInUse(wan)
  if (used) return phoneState(wan, used, `${used.name} · Connected`, `${used.name} · No internet`)
  const { port, mobile } = wan.spec
  if (cableWorks(wan)) return { text: `Port ${port} · Connected`, color: GREEN }
  if (offline(wan)) return { text: 'No internet connection chosen', color: GREY }
  const idle = mobile === false ? undefined : wan.status.mobile.find((p) => !p.sharing)
  if (port == null && mobile) {
    if (idle) return { text: `${idle.name} · Not sharing`, color: AMBER, hint: turnOn(idle) }
    return wan.status.mobile.length ? { text: 'Checking…', color: GREY } : { text: 'No mobile modem', color: AMBER, hint: 'Plug in the mobile modem' }
  }
  const unused = mobile === false && wan.status.mobile.find((p) => p.sharing)
  const tether = unused ? choose(unused) : idle && turnOn(idle)
  if (port == null) {
    // A box with one port has no free port to choose from: the cable goes into that one (#278).
    const [only, ...more] = wan.status.ports
    const into = only !== undefined && more.length === 0 ? `port ${only}` : 'a free port'
    return { text: 'No internet cable', color: AMBER, hint: tether ?? `Plug the internet cable into ${into}` }
  }
  // Only a WAN set by hand is on a port with no lease: the cable goes there.
  if (!wan.status.lease) return { text: `Port ${port} · No internet cable`, color: AMBER, hint: tether ?? `Plug the internet cable into port ${port}` }
  return { text: `Port ${port} · No internet`, color: AMBER, hint: tether ?? 'The internet cable is in, but no internet comes through' }
}

/** A phone in one line, as its sheet has it. One that doesn't share its internet is a problem only while the home has none and wants it. */
export function phoneState(wan: Wan, phone: Phone, works = 'In use', fails = 'No internet'): InternetState {
  if (phone.in_use) return phone.internet ? { text: works, color: GREEN } : { text: fails, color: AMBER, hint: `Check the mobile data on ${phone.name}` }
  const wanted = down(wan) && !online(wan)
  if (phone.sharing && wan.spec.mobile !== false) return { text: 'Waiting', color: GREY }
  if (phone.sharing) return wanted ? { text: 'Not used', color: AMBER, hint: choose(phone) } : { text: 'Not used', color: GREY }
  return online(wan) || wan.status.checking || wan.spec.mobile === false ? { text: 'Not sharing', color: GREY } : { text: 'Not sharing', color: AMBER, hint: turnOn(phone) }
}

/** What to say while the internet is down: what is used until it is back, or what to do; nothing while it isn't. */
export function trouble(wan: Wan): string | undefined {
  if (!down(wan)) return undefined
  return online(wan) ? `Using ${phoneInUse(wan)!.name} until it is back` : internetState(wan).hint
}
