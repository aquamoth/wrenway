// The access groups as the appliance has them, live: every group, or one by its id.
import type { Group } from '../api/client'
import { useLive } from '../api/live'

/** Every access group, in the order the appliance offers them; `undefined` until it has said. */
export const useGroups = (): Group[] | undefined => useLive('groups')

/** One access group by its id; `undefined` until the appliance has said, or for an id it doesn't have. */
export function useGroup(id: string): Group | undefined {
  return useGroups()?.find((g) => g.id === id)
}
