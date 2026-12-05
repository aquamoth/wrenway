// A name at the other end of a cable (#172, #173): in a hub's port panel, a "Connected to" row, a
// link row. On the Network tab it is a link that follows the cable there (./follow.ts); elsewhere
// there is no map to follow it on, so the name is plain.
import type { ReactNode } from 'react'
import type { Follow, Target } from './follow'

export function FollowLink({ to, follow, children }: { to: Target; follow?: Follow; children: ReactNode }) {
  if (!follow) return <>{children}</>
  return (
    <button type="button" onClick={() => follow(to)} className="font-semibold text-blue-600 underline decoration-blue-300 underline-offset-2">
      {children}
    </button>
  )
}
