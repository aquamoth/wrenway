// A real page load onto the Home tab (`#home`), for when the router comes back changed or restarted:
// after a restart, once a restore is in place, and once an install is back from its disk. The page is
// loaded afresh rather than switched in place, so nothing on screen is left over from before, and it
// can't be taken for a stale view.
export function loadHome() {
  history.replaceState(null, '', `${location.pathname}${location.search}#home`)
  location.reload()
}
