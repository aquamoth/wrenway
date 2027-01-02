# Can a web page draw a floor plan with the phone's camera?

For someone who has no floor plan to measure their Wi-Fi on (#421). This asks whether a plain web page can make a simple one in Chrome on Android (WebXR), well enough to walk on with "Follow me as I walk" (#523).

**Not answered yet: no phone has tried it.** The page below is the test.

## What it tries

- **Corners someone marks.** They aim the middle of the screen at where two walls meet the floor. The page knows how high the floor is and where the phone looks, and so where the corner is. Where furniture hides the floor they aim at the same corner at the ceiling, whose height they first show once.
- **Walls Chrome finds by itself** (`plane-detection`), at the same time and drawn apart, to see what they are worth. [Chrome ships it on Android](https://groups.google.com/a/chromium.org/g/blink-dev/c/FaVm-dsox4U).

Nearly square corners are made square afterwards. When the phone's map turns from one frame to the next, that is undone, as in `follow.ts`.

## What to find out

- How far off the walls' lengths are, and how the rooms lie to each other
- Whether corners behind furniture can be marked at the ceiling
- How many of the walls Chrome finds, white ones too
- Whether anybody would do it for a whole home

## The test page

[`floor-plan-from-camera/`](floor-plan-from-camera/): `index.html` is the page, `serve.mjs` serves it over HTTPS with a self-signed certificate, `try.mjs` marks a made-up home of two rooms in Chromium.

```sh
node serve.mjs <folder outside the repository> 8443
node try.mjs https://localhost:8443/ <node_modules/@playwright/test> <folder for pictures>
```

The made-up home passes: every wall within 0.05 m, by the floor and by the ceiling, and across a jump of the phone's map. It proves the page's sums, nothing about ARCore.

A recording shows the inside of a home: it stays out of the repository.
