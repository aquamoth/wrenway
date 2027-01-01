# Can a web page follow where the phone is, for the heatmaps?

The Wi-Fi heatmaps (issue #421) are measured by tapping the floor plan where one stands. This asks whether a plain web page can follow the phone's position instead, by WebXR (`immersive-ar`) in Chrome on Android, so that Wrenway needs no native app for it.

**Not answered yet: the page has not been tried on a phone.**

## Known without a phone

- **A certificate that was clicked through counts as secure.** Chromium 159 on a desktop, its warning clicked through by hand: `isSecureContext` is true and `navigator.xr` is there. (`isSessionSupported('immersive-ar')` is false, as a desktop has no AR.)
- **Chrome should not mind the certificate when AR starts.** Its permission check asks only whether the address is trustworthy, which every `https` one is, and not how its certificate was accepted ([`permission_context_base.cc`](https://chromium.googlesource.com/chromium/src/+/main/components/permissions/permission_context_base.cc), `IsPermissionAvailableToOrigins`). Read in the source, not seen on a phone.
- **Lost tracking is a missing position.** Chrome gives no viewer pose unless ARCore says it is tracking ([`arcore_impl.cc`](https://chromium.googlesource.com/chromium/src/+/main/device/vr/android/arcore/arcore_impl.cc)). It doesn't tell why.
- **ARCore corrects its map as it goes.** Anchors move with the corrections; a position kept as plain numbers does not. The page gives the drift both ways.
- Chrome keeps the screen on during AR.
- Safari on iPhone has no WebXR.

## Only a phone can tell

Whether AR starts there, the drift, how well the dot fits the rooms, the height on the stairs, and whether tracking survives a low phone, the dark, a doorway and the stairs.

## The test page

[`ar-phone-position/`](ar-phone-position/): `index.html` is the page, `serve.mjs` serves it over HTTPS with a self-signed certificate of the router's kind, `try.mjs` walks it through Chromium with Meta's WebXR emulator (`iwer` 2.1.1).

```sh
node serve.mjs <folder outside the repository> 8443
node try.mjs https://localhost:8443/ <iwer.min.js> <node_modules/@playwright/test> <folder for pictures>
```

The emulated walk passes: distance, drift with and without a corrected map, the plan's scale and turn, height, lost tracking, and that the image never leaves the page. It proves the page's sums, nothing about ARCore.

A walk that is sent to the computer shows the inside of a home: it stays out of the repository.
