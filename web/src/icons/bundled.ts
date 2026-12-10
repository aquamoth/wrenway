// The icons in the main bundle, by their names in Tabler's pack: every one the web UI draws by
// default (a device's, each system's, each built-in group's) and every one the picker offers first, so the icons a
// household mostly uses draw at once, with no chunk to load. The build checks each is in the pack
// (web/tabler.ts). Its imports name their files whole, since the build reads it too.
import { DEVICE_ICON, LIKELY_DEVICE_ICONS, OS_ICONS } from '../devices/icon.ts'
import { LIKELY_GROUP_ICONS, LOOK_ICONS } from '../groups/look.ts'
import { parseIcon } from './name.ts'

export const BUNDLED = [...new Set([DEVICE_ICON, ...Object.values(OS_ICONS), ...LOOK_ICONS, ...LIKELY_DEVICE_ICONS, ...LIKELY_GROUP_ICONS].map((name) => parseIcon(name)?.icon ?? name))]
