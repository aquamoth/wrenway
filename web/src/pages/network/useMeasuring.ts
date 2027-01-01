// Measuring the Wi-Fi with the phone this page is open on (#421): while it goes on, the page tells the
// appliance about once a second which place the phone stands at, which also keeps the phone awake to
// answer the access points, and has back how it goes.
import { useEffect, useState } from 'react'
import { api, isUnreachable, type Schemas } from '../../api/client'
import { SILENT, write } from '../../api/write'
import type { Measuring } from './coverage'

const EVERY = 1_000

export type Spot = Schemas['Spot']

/** Measures while `on`. `refused` is why the appliance won't, in its words. */
export function useMeasuring(on: boolean) {
  const [spot, setSpot] = useState<Spot>()
  const [measuring, setMeasuring] = useState<Measuring>()
  const [refused, setRefused] = useState<string>()
  // Each time begins with nowhere tapped.
  const [wasOn, setWasOn] = useState(on)
  if (on !== wasOn) {
    setWasOn(on)
    setSpot(undefined)
    setMeasuring(undefined)
    setRefused(undefined)
  }

  useEffect(() => {
    if (!on) return
    let over = false
    let next = 0
    const tell = async () => {
      const { data, refusal } = await write(api.PUT('/api/v1/floor-plans/measuring', { body: { place: spot ?? null } }), SILENT)
      if (over) return
      if (data) setMeasuring(data)
      // The page says by itself that it can't reach the router.
      if (!refusal || !isUnreachable(refusal)) setRefused(refusal?.message)
      next = window.setTimeout(tell, EVERY)
    }
    void tell()
    return () => {
      over = true
      clearTimeout(next)
    }
  }, [on, spot])

  useWake(on)

  // Felt by whoever doesn't look at the phone, where it can.
  const done = !!measuring?.place?.done
  useEffect(() => {
    if (done) navigator.vibrate?.(300)
  }, [done])

  return {
    spot,
    measuring,
    refused,
    stand: (to: Spot | undefined) => {
      setSpot(to)
      setMeasuring((had) => had && { ...had, place: null })
    },
  }
}

/** Keeps the screen on, where the browser can. */
function useWake(on: boolean) {
  useEffect(() => {
    if (!on || !navigator.wakeLock) return
    let over = false
    let lock: WakeLockSentinel | undefined
    // The browser lets go of it while the page is hidden.
    const hold = async () => {
      if (document.visibilityState !== 'visible') return
      const got = await navigator.wakeLock.request('screen').catch(() => undefined)
      if (over) void got?.release()
      else lock = got
    }
    void hold()
    document.addEventListener('visibilitychange', hold)
    return () => {
      over = true
      document.removeEventListener('visibilitychange', hold)
      void lock?.release()
    }
  }, [on])
}
