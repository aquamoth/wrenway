# Can a web page draw a floor plan with the phone's camera?

For someone who has no floor plan to measure their Wi-Fi on (#421). This asks whether a plain web page can make a simple one in Chrome on Android (WebXR), well enough to walk on with "Follow me as I walk" (#523).

**Yes, good enough for a heat map, if the turns the phone misses can be caught.** Someone shows each room's corners at the ceiling; the phone finds the ceiling's height and the path between the rooms puts them in place. A whole ground floor of six rooms, walked in under seven minutes, comes out typically 0.3 m and at most 0.6 m off a drawn plan, **once two missed turns are put right by hand**. Live it came out wrong from the fifth room on. The page now asks the phone's motion sensor how far it turned, which no phone has tried. The walls Chrome finds by itself are no use.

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

## The third try: a whole ground floor

Six rooms, all at the ceiling, 2027-01-02. Four rooms came out right live. Then:

- **The phone has two maps of the home, turned by about 100 degrees to each other**, and went from one to the other and back while it had lost track, for 2.9 to 3.9 seconds and for 2.0. Whoever held it turned meanwhile, so what it told looked like nothing much: 0.2 m and 71 degrees, then 0.1 m and 8 degrees. From position and heading alone this can't be told from a phone that kept its map.
- **The page took the first for a phone that hadn't turned**, and got the height wrong too, by about 0.75 m, as the phone had been lowered. In the fifth room the phone was then "at the ceiling", and three corners fell on one spot.
- **In the sixth room the first corner was shown three times**, and the room closed at the second one.

Worked through again with the page's own sums, but with these put right by hand: the two turns, the fifth room's height (its fourth corner is taken from the other three), and the sixth room's repeated corners. The home's rooms are then 0.06 to 0.6 m off, half of the corners within 0.31 m. Each room by itself is within 0.16 m, but about 5 % small: Chrome sees the ceiling a few centimetres low, which counts for more the higher the phone is held.

## What the page does now

The one who walked found showing a corner at the floor, and both sides of every door, a nuisance: it is for a heat map, not a building permit. The recordings show that neither is needed.

- **The ceiling's height** comes from the level surface Chrome sees overhead (`plane-detection`). It gave 2.40 m in both recordings; shown by hand it came to 2.57 and 2.43 m. Until it is found 2.40 m is taken, and corners shown before are put right when it is.
- **The path joins the rooms.** When the phone comes back on another map, the path goes on where it was lost, at the speed it had. In the recording the phone had moved 0.47 m and 0.34 m while it was lost. Each room is then turned by the little it takes to lie square to the first, and moved by at most 1 m to meet a wall it faces.
- **The motion sensor tells how far the phone turned while it was lost** (`deviceorientation`; it needs no camera). Where that and the phone's own heading differ by more than 11 degrees it is on another map. Whether Chrome goes on giving it during augmented reality isn't documented that we found; the recording tells. Without it the page goes by the distance alone.
- **How high the phone is** is never guessed after a loss: the floor tells.
- **Doors are where the path goes through a wall**, 0.8 m wide, or wider where it does so in places further apart than that. All four openings of the recording were found, and no others.
- **A corner shown before closes the room**, the first or a later one: in the second try all three rooms were closed by showing the first again, without being asked to.
- **Too near the ceiling** nothing can be shown, and the page asks for the phone to be held lower.

## What was tried

- **Corners someone marks.** They aim the middle of the screen at the corner. The page knows how high the floor and the ceiling are and where the phone looks, and so where the corner is.
- **Walls Chrome finds by itself** (`plane-detection`). [Chrome ships it on Android](https://groups.google.com/a/chromium.org/g/blink-dev/c/FaVm-dsox4U). They are still recorded, no longer shown.

Nearly square corners are made square afterwards.

## Still to find out

- Whether the motion sensor goes on during augmented reality, and how well it agrees with the phone's heading. "Follow me as I walk" (#523) asks where someone is after such a loss, and could do without
- A sloping ceiling, and one that Chrome doesn't find
- How the size is put right: one known length would do

## The test page

[`floor-plan-from-camera/`](floor-plan-from-camera/): `index.html` is the page, `serve.mjs` serves it over HTTPS with a self-signed certificate, `try.mjs` marks a made-up home of two rooms in Chromium.

```sh
node serve.mjs <folder outside the repository> 8443
node try.mjs https://localhost:8443/ <node_modules/@playwright/test> <folder for pictures>
```

The made-up home passes: every wall within 0.06 m, corners put right once the ceiling is found, and the second room and its door in place although the phone's map turned on the way while whoever held it turned too. It proves the page's sums, nothing about ARCore.

A recording shows the inside of a home: it stays out of the repository.
