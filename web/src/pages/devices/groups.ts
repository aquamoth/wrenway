// The names of the built-in access groups, until the `groups` resource serves them (the daily
// view's groups slice), at which point the page reads them from there instead.
const NAMES: Record<string, string> = { untrusted: 'Untrusted' }

export const groupName = (id: string) => NAMES[id] ?? id
