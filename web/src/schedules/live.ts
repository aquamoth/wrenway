// The schedules as the appliance has them, live: every schedule, or one by its id.
import type { Schedule } from '../api/client'
import { useLive } from '../api/live'

/** Every schedule, oldest first; `undefined` until the appliance has said. */
export const useSchedules = (): Schedule[] | undefined => useLive('schedules')

/** One schedule by its id; `undefined` until the appliance has said, or once it is deleted. */
export function useSchedule(id: string): Schedule | undefined {
  return useSchedules()?.find((s) => s.id === id)
}
