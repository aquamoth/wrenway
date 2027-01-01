# Can a web page follow where the phone is, for the heatmaps?

The Wi-Fi heatmaps (issue #421) are measured by tapping the floor plan where one stands. This asks whether a plain web page can follow the phone's position instead, by WebXR (`immersive-ar`) in Chrome on Android, so that Wrenway needs no native app for it.

**So far: it starts on the router's kind of certificate, and follows a walk to within some 0.2 m as long as ARCore's map holds. But the map jumped twice in five minutes, and after a jump the dot is metres off.** A second walk is to tell how a page copes with the jumps.

## The first walk

One Android phone with Chrome 159, five and a half minutes, 47 m on one floor, 2027-01-01.

- **AR starts on a self-signed certificate that was clicked through.** `isSecureContext` and `isSessionSupported('immersive-ar')` are true, and the session starts with the overlay and anchors.
- **Between jumps the drift is small.** Five taps on the plan over two minutes and some 20 m, in different rooms, fit one plain turn and scale to within 0.16 m, the finger's own error included.
- **The map jumps.** Once by 7.7 m and 84 degrees from one frame to the next, with no more warning than a single frame without a position; later by 1.1 m, as the phone came back to where it started.
- **The big jump came between the two spots that place the plan.** One spot was then in the old map and one in the new, so the dot was 0.6 to 2.0 m off for the rest of the walk. The start anchor did not move with that jump.
- **Back at the start it was off by 0.01 m against the anchor and 0.24 m without it.** That is after the 1.1 m jump, which was ARCore recognising the place: just before, it was about a metre off.
- **Undoing the jumps afterwards did not work** with four positions a second: the start came out 2.1 m off. The page now keeps every frame around a jump.
- Lost four times, one of them for 9 s before the walk began, the others for a single frame.

Not tried: the stairs, the dark, a phone held low, a closed door. The buttons for them were not understood, so the page now leads through the walk a step at a time.

## Known without a phone

- **A certificate that was clicked through counts as secure.** Chromium 159 on a desktop, its warning clicked through by hand: `isSecureContext` is true and `navigator.xr` is there. (`isSessionSupported('immersive-ar')` is false, as a desktop has no AR.)
- **Why the certificate does not matter.** Chrome's permission check asks only whether the address is trustworthy, which every `https` one is, and not how its certificate was accepted ([`permission_context_base.cc`](https://chromium.googlesource.com/chromium/src/+/main/components/permissions/permission_context_base.cc), `IsPermissionAvailableToOrigins`).
- **Lost tracking is a missing position.** Chrome gives no viewer pose unless ARCore says it is tracking ([`arcore_impl.cc`](https://chromium.googlesource.com/chromium/src/+/main/device/vr/android/arcore/arcore_impl.cc)). It doesn't tell why.
- **ARCore corrects its map as it goes.** Anchors move with the corrections; a position kept as plain numbers does not. The page gives the drift both ways.
- Chrome keeps the screen on during AR.
- Safari on iPhone has no WebXR.

## Only a phone can tell

How often the map jumps, whether a page can undo that or has to ask for a new tap, the height on the stairs, and whether tracking survives a low phone, the dark, a closed door and the stairs.

## The test page

[`ar-phone-position/`](ar-phone-position/): `index.html` is the page, `serve.mjs` serves it over HTTPS with a self-signed certificate of the router's kind, `try.mjs` walks it through Chromium with Meta's WebXR emulator (`iwer` 2.1.1).

```sh
node serve.mjs <folder outside the repository> 8443
node try.mjs https://localhost:8443/ <iwer.min.js> <node_modules/@playwright/test> <folder for pictures>
```

The emulated walk passes: distance, drift with and without a corrected map, the plan's scale and turn, height, lost tracking, a jump, and that the image never leaves the page. It proves the page's sums, nothing about ARCore.

A walk that is sent to the computer shows the inside of a home: it stays out of the repository.
