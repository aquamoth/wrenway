# Can a web page follow where the phone is, for the heatmaps?

The Wi-Fi heatmaps (issue #421) are measured by tapping the floor plan where one stands. This asks whether a plain web page can follow the phone's position instead, by WebXR (`immersive-ar`) in Chrome on Android, so that Wrenway needs no native app for it.

**Yes, on Android with Chrome.** It starts on the router's kind of certificate, follows a walk closely enough to place measurements (taps within 0.1 to 0.6 m of the dot while its map holds, the finger's error included) and knows the floor by the height. One thing has to be handled by the page: after the phone loses track, its map may come back turned, and the dot is metres off until it is put right. Two taps put it right.

iPhones have no WebXR in Safari, so tapping each place has to stay.

## What the heatmaps would need

- **Two taps to begin**, far apart, place the phone on the plan. Then it places itself.
- **After losing track for more than a moment, don't trust the dot.** Ask for a tap at once and a second one a few metres on. On the recorded walk that brought the next place from 2.2 m off to 0.3 m.
- **A jump between two frames is the map's, not the phone's.** When the phone finds its old map again, the jump tells how the two maps lie to each other, and every place measured since the loss can be moved to where it belongs.
- **Use the height for the floor**, not for anything finer: it came back 0.14 m off after the stairs.

None of this is built. A native app would most likely meet the same jumps, since Chrome's AR is ARCore, which is what an app would use.

## The first walk

One Android phone with Chrome 159, five and a half minutes, 47 m on one floor, 2027-01-01.

- **AR starts on a self-signed certificate that was clicked through.** `isSecureContext` and `isSessionSupported('immersive-ar')` are true, and the session starts with the overlay and anchors.
- **Between jumps the drift is small.** Five taps on the plan over two minutes and some 20 m, in different rooms, fit one plain turn and scale to within 0.16 m, the finger's own error included.
- **The map jumps.** Once by 7.7 m and 84 degrees from one frame to the next, with no more warning than a single frame without a position; later by 1.1 m, as the phone came back to where it started.
- **The big jump came between the two spots that place the plan.** One spot was then in the old map and one in the new, so the dot was 0.6 to 2.0 m off for the rest of the walk. The start anchor did not move with that jump.
- **Back at the start it was off by 0.01 m against the anchor and 0.24 m without it.** That is after the 1.1 m jump, which was ARCore recognising the place: just before, it was about a metre off.
- **Undoing the jumps afterwards did not work** with four positions a second: the start came out 2.1 m off. The page now keeps every frame around a jump.
- Lost four times, one of them for 9 s before the walk began, the others for a single frame.

The buttons for low, dark, door and stairs were not understood, so the page now leads through the walk a step at a time.

## The second walk

The same phone, guided by the page: over four minutes, 52 m, two floors, 2027-01-01.

| Step | The dot was off by | Lost track |
| --- | --- | --- |
| Another room, on the bed | 0.09 m | 11.5 s |
| Another room (meant to be with the phone low) | 3.7 m | no |
| Dark room | 2.2 m | no |
| Closed door | 0.55 m | one frame |
| Down the stairs | height -2.63 m | 0.1 s |
| Up again | height +0.14 m | one frame |
| Back at the start | 0.01 m (0.06 m without the anchor) | no |

- **The two bad ones come from the bed, not from the dark.** When tracking came back after 11.5 s the place was right, but the map was turned by some 78 degrees.
- **ARCore then had two maps and flipped between them**: three jumps, of 6.4, 4.9 and 3.9 m. They are one and the same flip: worked out from each jump by itself, they agree within about 1 degree and 0.2 m.
- **Undone, the two bad places fit**: 3.7 m becomes 0.4 to 0.6 m, and 2.2 m becomes 0.4 to 0.6 m, whichever of the jumps is used.
- **Two taps do the same without waiting for a jump.** With the first two taps after the loss as the new fix, the third is 0.3 m off. Two taps closer together gave 0.8 m.
- While lost, the page gets no position at all, and no reason.

Both walks had the big jumps, and both had lost track for about ten seconds before the first of them. On the first walk, with four positions a second, the jumps could not be undone; on the second, with every frame, they could.

**Still not known:** the phone held low. The instruction at the top of the page was not seen, so it was held as usual. What the page asks for has to stand where one looks while walking, by the dot. How dark the dark room was isn't recorded either. Only one phone and one home have been tried.

## Known without a phone

- **A certificate that was clicked through counts as secure.** Chromium 159 on a desktop, its warning clicked through by hand: `isSecureContext` is true and `navigator.xr` is there. (`isSessionSupported('immersive-ar')` is false, as a desktop has no AR.)
- **Why the certificate does not matter.** Chrome's permission check asks only whether the address is trustworthy, which every `https` one is, and not how its certificate was accepted ([`permission_context_base.cc`](https://chromium.googlesource.com/chromium/src/+/main/components/permissions/permission_context_base.cc), `IsPermissionAvailableToOrigins`).
- **Lost tracking is a missing position.** Chrome gives no viewer pose unless ARCore says it is tracking ([`arcore_impl.cc`](https://chromium.googlesource.com/chromium/src/+/main/device/vr/android/arcore/arcore_impl.cc)). It doesn't tell why.
- **ARCore corrects its map as it goes.** Anchors move with the corrections; a position kept as plain numbers does not. The page gives the drift both ways.
- Chrome keeps the screen on during AR.
- Safari on iPhone has no WebXR.

## The test page

[`ar-phone-position/`](ar-phone-position/): `index.html` is the page, `serve.mjs` serves it over HTTPS with a self-signed certificate of the router's kind, `try.mjs` walks it through Chromium with Meta's WebXR emulator (`iwer` 2.1.1).

```sh
node serve.mjs <folder outside the repository> 8443
node try.mjs https://localhost:8443/ <iwer.min.js> <node_modules/@playwright/test> <folder for pictures>
```

The emulated walk passes: distance, drift with and without a corrected map, the plan's scale and turn, height, lost tracking, a jump, and that the image never leaves the page. It proves the page's sums, nothing about ARCore.

A walk that is sent to the computer shows the inside of a home: it stays out of the repository.
