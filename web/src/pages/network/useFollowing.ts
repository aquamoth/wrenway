// Follows the phone this page is open on as someone walks with it (#523), by the browser's augmented reality
// (WebXR, `immersive-ar`: Chrome on Android, none on an iPhone). What the positions come to on the floor plans is
// follow.ts's.
//
// The browser asks for the camera, which sees how the phone moves. This page is never given its picture, and the
// whole page is what lies over it, so nobody sees it either. Only where on a plan the phone is goes to the router.
import { useCallback, useEffect, useState } from 'react'
import { follower, type Followed, type Pose } from './follow'
import type { Pt } from './layout'
import { setLevel } from './level'

/** How often the page shows where the phone is, in milliseconds. */
const SHOWN_EVERY = 100

/** A phone being followed: where it is just now, for `useSyncExternalStore`, and what whoever walks tells. */
export type Following = {
  now: () => Followed
  subscribe: (listener: () => void) => () => void
  /** They tapped where they stand, on a plan of `level`. */
  tap: (at: Pt, level: number) => void
  again: () => void
  end: () => void
}

/** Follows the phone once `start` is called, until `stop`, or while `on`. `can` is whether the browser may be able to. */
export function useFollowing(on: boolean) {
  const [can, setCan] = useState(false)
  const [following, setFollowing] = useState<Following>()
  useEffect(() => {
    void navigator.xr?.isSessionSupported('immersive-ar').then(setCan, () => {})
  }, [])
  useEffect(() => {
    if (following && !on) following.end()
  }, [following, on])
  useEffect(() => () => following?.end(), [following])
  /** From a tap: the browser asks for the camera only then. */
  const start = useCallback(async (level: number) => {
    try {
      setFollowing(await follow(level, () => setFollowing(undefined)))
    } catch (e) {
      // Whoever says no may say yes another time. Anything else is in the phone's way for good.
      if (!(e instanceof DOMException && e.name === 'NotAllowedError')) setCan(false)
    }
  }, [])
  return { can: can && !following, following: on ? following : undefined, start }
}

async function follow(level: number, onEnd: () => void): Promise<Following> {
  // The whole page, as its sheets and dialogs are drawn into the body.
  const session = await navigator.xr!.requestSession('immersive-ar', { requiredFeatures: ['local', 'dom-overlay'], domOverlay: { root: document.body } })
  const phone = follower(level)
  let over = false
  const end = () => {
    if (!over) void session.end().catch(() => {})
  }
  try {
    // The browser gives no positions without something to draw on.
    const gl = document.createElement('canvas').getContext('webgl2', { xrCompatible: true })
    if (!gl) throw new Error('no WebGL')
    await session.updateRenderState({ baseLayer: new XRWebGLLayer(session, gl) })
    const space = await session.requestReferenceSpace('local')
    const onFrame = (_: number, frame: XRFrame) => {
      if (over) return
      session.requestAnimationFrame(onFrame)
      const pose = frame.getViewerPose(space)
      // None while it has lost track, or one it only guesses.
      phone.tells(seconds(), pose && !pose.emulatedPosition ? poseOf(pose.transform) : undefined)
    }
    session.requestAnimationFrame(onFrame)
  } catch (e) {
    end()
    throw e
  }

  let now = phone.followed(seconds())
  const listeners = new Set<() => void>()
  const look = () => {
    const was = now.level
    now = phone.followed(seconds())
    if (now.level !== was) setLevel(now.level)
    for (const listener of listeners) listener()
  }
  const timer = window.setInterval(look, SHOWN_EVERY)
  session.addEventListener('end', () => {
    over = true
    clearInterval(timer)
    onEnd()
  })
  return {
    now: () => now,
    subscribe: (listener) => {
      listeners.add(listener)
      return () => void listeners.delete(listener)
    },
    tap: (at, level) => {
      if (phone.taps(seconds(), at, level)) look()
    },
    again: () => {
      phone.again()
      look()
    },
    end,
  }
}

const seconds = () => performance.now() / 1000

/**
 * Where a camera is, and which way it points as seen from above. Between upright and flat, as a phone is held,
 * both the way it looks and its upper edge point there.
 */
export function poseOf({ position, orientation }: Pick<XRRigidTransform, 'position' | 'orientation'>): Pose {
  const { x, y, z, w } = orientation
  const ahead = { x: -2 * (x * z + w * y), y: -2 * (y * z - w * x), z: -(1 - 2 * (x * x + y * y)) }
  const edge = { x: 2 * (x * y - w * z), z: 2 * (y * z + w * x) }
  const down = ahead.y < 0 ? 1 : -1
  return { x: position.x, y: position.y, z: position.z, heading: Math.atan2(ahead.x + down * edge.x, -(ahead.z + down * edge.z)) }
}
