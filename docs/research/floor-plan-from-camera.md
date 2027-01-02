# Can a web page draw a floor plan with the phone's camera?

For someone who has no floor plan to measure their Wi-Fi on (#421). This asks whether a plain web page can make a simple one in Chrome on Android (WebXR), well enough to walk on with "Follow me as I walk" (#523).

**Yes, good enough for a heat map, going by one recorded walk.** Someone shows each room's corners at the ceiling; the phone finds the ceiling's height and the path between the rooms puts them in place. Rooms came out within 2 to 13 cm of a drawn plan, and three of them together typically within 0.1 to 0.3 m, at most 0.5 m. The page that does this by itself hasn't been tried on a phone: the numbers are the second try's recording, worked through afterwards with the page's own sums. The walls Chrome finds by itself are no use.

## The first try

One Android phone with Chrome 159, one furnished room with four corners, all marked at the floor, 2027-01-02. Compared with the home's own plan, whose scale was taken from the usual widths of its doors and windows, so a few per cent of the size is uncertain.

- **The corners were 3 to 8 cm off**, and the walls, once made square, 2 to 7 cm. The corners' angles were up to 3 degrees off before that.
- **It took about 50 seconds** for the four corners, each from about a metre away. An attempt before it was undone by the one who made it; what went wrong isn't known.
- **The phone lost track for 3.4 seconds** between the third corner and the fourth, and was 0.24 m from where it had been when it came back. That may be why the room came out slightly askew.
- **Chrome found 11 pieces of upright surface and no whole wall.** The longest was 1.4 m, and most stood well inside the room: furniture.
- **The ceiling** was 2.6 m up by the page's own measure. No corner was marked there in the end.

## The second try: three rooms in a row

The same phone and home, 2027-01-02, under seven minutes for 24, 7 and 13 corners. Jogs, a bay window and cupboards came out too. Corners that are on the drawn plan as well:

| Room | Marked at | Typically off | At most |
| --- | --- | --- | --- |
| First | the ceiling, but for one | 4 cm | 6 cm |
| Second | the floor | 3 cm | 4 cm |
| Third | the floor | 8 cm | 13 cm |

- **The ceiling is the better place to aim.** It is as exact, nothing stands in the way, and most of the corners in the largest room were marked from a handful of spots. At the floor the phone was carried to within a metre of each. The one who did it asked for it to be the default.
- **The rooms don't line up.** With the first in place, the second is 1.2 to 1.9 m off and turned by 13 degrees, and the third up to 5.5 m off. The third is turned by 79 degrees against the second.
- **The phone lost track between them**, for 1.0 and for 0.5 seconds. After the half second its map had turned by nearly a quarter. That is too slow for a jump between two frames and too short for a loss that `follow.ts` mistrusted, so "Follow me as I walk" would have gone on in the wrong direction. It asks again now (#523).
- **The first attempt of all was undone because the page wasn't understood.**

## What the page does now

The one who walked found showing a corner at the floor, and both sides of every door, a nuisance: it is for a heat map, not a building permit. The recordings show that neither is needed.

- **The ceiling's height** comes from the level surface Chrome sees overhead (`plane-detection`). It gave 2.40 m in both recordings; shown by hand it came to 2.57 and 2.43 m. Until it is found 2.40 m is taken, and corners shown before are put right when it is.
- **The path joins the rooms.** When the phone comes back on another map, the path goes on where it was lost, at the speed it had. In the recording the phone had moved 0.47 m and 0.34 m while it was lost. Each room is then turned by the little it takes to lie square to the first, and moved by at most 0.6 m to meet a wall it faces.
- **Doors are where the path goes through a wall**, 0.8 m wide, or wider where it does so in places further apart than that. All four openings of the recording were found, and no others.
- **The first corner again closes the room**, as all three rooms had been closed that way without being asked to.

## What was tried

- **Corners someone marks.** They aim the middle of the screen at the corner. The page knows how high the floor and the ceiling are and where the phone looks, and so where the corner is.
- **Walls Chrome finds by itself** (`plane-detection`). [Chrome ships it on Android](https://groups.google.com/a/chromium.org/g/blink-dev/c/FaVm-dsox4U). They are still recorded, no longer shown.

Nearly square corners are made square afterwards.

## Still to find out

- Whether it does as well live, and over a whole level: what is off adds up from room to room
- A loss in the middle of a room, or a long one
- A sloping ceiling, and one that Chrome doesn't find

## The test page

[`floor-plan-from-camera/`](floor-plan-from-camera/): `index.html` is the page, `serve.mjs` serves it over HTTPS with a self-signed certificate, `try.mjs` marks a made-up home of two rooms in Chromium.

```sh
node serve.mjs <folder outside the repository> 8443
node try.mjs https://localhost:8443/ <node_modules/@playwright/test> <folder for pictures>
```

The made-up home passes: every wall within 0.06 m, by the floor and by the ceiling, corners put right once the ceiling is found, and the second room and its door in place although the phone's map turned on the way. It proves the page's sums, nothing about ARCore.

A recording shows the inside of a home: it stays out of the repository.
