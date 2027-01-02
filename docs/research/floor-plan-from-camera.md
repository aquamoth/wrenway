# Can a web page draw a floor plan with the phone's camera?

For someone who has no floor plan to measure their Wi-Fi on (#421). This asks whether a plain web page can make a simple one in Chrome on Android (WebXR), well enough to walk on with "Follow me as I walk" (#523).

**Promising for one room, if someone marks the corners.** They came out within 3 to 8 cm of a drawn plan. The walls Chrome finds by itself are no use. How several rooms lie to each other hasn't been tried.

## The first try

One Android phone with Chrome 159, one furnished room with four corners, all marked at the floor, 2027-01-02. Compared with the home's own plan, whose scale was taken from the usual widths of its doors and windows, so a few per cent of the size is uncertain.

- **The corners were 3 to 8 cm off**, and the walls, once made square, 2 to 7 cm. The corners' angles were up to 3 degrees off before that.
- **It took about 50 seconds** for the four corners, each from about a metre away. An attempt before it was undone by the one who made it; what went wrong isn't known.
- **The phone lost track for 3.4 seconds** between the third corner and the fourth, and was 0.24 m from where it had been when it came back. That may be why the room came out slightly askew.
- **Chrome found 11 pieces of upright surface and no whole wall.** The longest was 1.4 m, and most stood well inside the room: furniture.
- **The ceiling** was 2.6 m up by the page's own measure. No corner was marked there in the end.

## What it tries

- **Corners someone marks.** They aim the middle of the screen at where two walls meet the floor. The page knows how high the floor is and where the phone looks, and so where the corner is. Where furniture hides the floor they aim at the same corner at the ceiling, whose height they first show once.
- **Walls Chrome finds by itself** (`plane-detection`), at the same time and drawn apart, to see what they are worth. [Chrome ships it on Android](https://groups.google.com/a/chromium.org/g/blink-dev/c/FaVm-dsox4U).

Nearly square corners are made square afterwards. When the phone's map turns from one frame to the next, that is undone, as in `follow.ts`.

## Still to find out

- How several rooms lie to each other
- Whether corners behind furniture can be marked at the ceiling
- Whether anybody would do it for a whole home

## The test page

[`floor-plan-from-camera/`](floor-plan-from-camera/): `index.html` is the page, `serve.mjs` serves it over HTTPS with a self-signed certificate, `try.mjs` marks a made-up home of two rooms in Chromium.

```sh
node serve.mjs <folder outside the repository> 8443
node try.mjs https://localhost:8443/ <node_modules/@playwright/test> <folder for pictures>
```

The made-up home passes: every wall within 0.05 m, by the floor and by the ceiling, and across a jump of the phone's map. It proves the page's sums, nothing about ARCore.

A recording shows the inside of a home: it stays out of the repository.
