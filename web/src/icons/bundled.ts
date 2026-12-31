// The icons in the main bundle, by their names in Tabler's pack: every one the web UI draws by
// default (a device's, each system's, each built-in group's, the internet's connections' and the router's) and every one the picker offers first (its Upload tile's
// too), so the icons a
// household mostly uses draw at once, with no chunk to load. The build checks each is in the pack
// (web/tabler.ts). Its imports name their files whole, since the build reads it too.
import { DEVICE_ICON, KIND_ICONS, LIKELY_DEVICE_ICONS, OS_ICONS } from '../devices/icon.ts'
import { CONNECTION_ICONS, LIKELY_GROUP_ICONS, LOOK_ICONS } from '../groups/look.ts'
import { INTERNET_ICON, MOBILE_ICON, OFFLINE_ICON, PHONE_ICON, USB_ICON } from '../wan/internet.ts'
import { tablerIcon, UPLOAD_ICON } from './name.ts'

export const BUNDLED = [...new Set([DEVICE_ICON, ...Object.values(OS_ICONS), ...Object.values(KIND_ICONS), ...LOOK_ICONS, ...Object.values(CONNECTION_ICONS), ...LIKELY_DEVICE_ICONS, ...LIKELY_GROUP_ICONS, PHONE_ICON, MOBILE_ICON, INTERNET_ICON, OFFLINE_ICON, USB_ICON, UPLOAD_ICON].map((name) => tablerIcon(name) ?? name))]
