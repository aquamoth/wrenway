# Can a web page draw a floor plan with the phone's camera?

For someone who has no floor plan to measure their Wi-Fi on (#421). This asks whether a plain web page can make a simple one in Chrome on Android (WebXR), well enough to walk on with "Follow me as I walk" (#523).

**Yes, good enough for a heat map.** Someone shows each room's corners at the ceiling and walks on. The phone finds the ceiling's height, its path puts the rooms in place, and its motion sensor catches the turns the camera misses. The last try, three rooms with the phone losing track on the way, came out typically 0.12 m and at most 0.25 m off a drawn plan, with nothing put right by hand. A whole ground floor of six rooms, walked before the motion sensor was used, came within 0.6 m once two missed turns were put right. The walls Chrome finds by itself are no use.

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

Worked through again with the page's own sums, but with these put right by hand: the two turns, the fifth room's height (its fourth corner is taken from the other three), and the sixth room's repeated corners. The home's rooms are then 0.06 to 0.6 m off, half of the corners within 0.31 m. Each room by itself is within 0.16 m, but about 5 % small (why: see the fourth try).

## The fourth try: the motion sensor

Three rooms and a wall that stands by itself, 2027-01-02, four and a half minutes, live.

- **Chrome goes on telling `deviceorientation` during augmented reality**: all 992 samples had it. Its heading and the phone's own differed by 1 to 7 degrees for nine samples in ten, and never drifted apart.
- **It caught the turn.** After 4.7 seconds without track the phone came back 0.13 m away and 28 degrees turned, which looks like nothing. By the motion sensor its map had turned by 67 degrees.
- **Four flips from one frame to the next**, by 3 to 4 m and 68 degrees, were undone as before.
- **The corners are 0.03 to 0.25 m off, half of them within 0.12 m**, all four shapes together and with one size for all. The size is 3 % small.
- **A moulding along the ceiling explains part of that.** It hides the real corner, so its edge against the ceiling was aimed at instead. That makes rooms too small and a wall one walks round too large, and so it was: the walls between two inner corners were 2 to 5 cm short in two of the rooms, and the wall that stands by itself was 5 to 6 cm too long. A height that is wrong would shrink both. About 3 cm a side fits best. The first room is 13 to 26 cm short, which this doesn't explain. The edge against the ceiling is still the one to aim at: with the phone 0.75 m below the ceiling and the corner 2.5 m away, each centimetre down the wall puts the corner about 3 cm too far out.
- **The wall that stands by itself** came out 0.05 to 0.13 m off: going round its four corners at the ceiling is all it takes.
- **The first room's closing corner** was 0.30 m from the first, as the phone had lost track in between, and became a corner of its own. The page now takes up to 0.35 m for the same corner.

## The fifth try: a dark room

One room of nine corners, 2027-01-02, with the new layout. Its owner called it terrible. The first eight corners took twenty seconds. Then the phone lost track five times in fifty seconds, once for six and a half.

- **The drift came after the loss, not during it.** With track again, the phone said it moved 0.9 m in 26 seconds while whoever held it most likely only turned round. What had been marked slid along, and nothing on the page could put it right. Its height jumped by half a metre, too.
- **A screenshot tells how far off it was.** The real corner was about 31 degrees up, by the picture. The page drew it at 18. Had it taken them to stand where they stood before the loss, it would have been at 29 to 32.
- **Speed tells a walk from drift.** In the recordings with good track, following only what moved faster than 0.2 m/s over a second kept the place within typically 0.04 to 0.4 m, at most 0.9. Of the drift it let in nothing. That is one recording of drift, so the limit may need to move.

The page now does this. From the first loss until the room is done, which way the phone points comes from the motion sensor, and where it is from where they stand, with the phone held 0.25 m in front of them. Marking goes on without the camera's track. "Lines are off" puts the lines back by aiming at the last corner once more. Only the made-up phone has tried it.

## How it is used

The one who walked found it exact enough and horrible to use, and wanted it to learn from measuring the Wi-Fi (#523). In the recordings they undid something in every walk, up to six times, and stood for more than a minute between two corners twice. Undo took back the last corner only, with the phone held up. The page is now laid out anew, and no phone has tried that yet:

- **The map is large and goes along**, with the same blue dot as where the Wi-Fi is measured. The camera has the upper half while corners are shown, and is gone in between.
- **A room at a time.** Once it is closed the phone is lowered and the map fills the screen. The next room begins when they say so.
- **Rooms that are done are out of the way.** Their lines used to be seen through the walls in the camera's picture, which was overwhelming, the more so after track was lost and they stood in the wrong place. Now the camera shows only the room being marked, and the map shows the others faintly.
- **What is off is dragged on the map**, a corner with its two walls or a whole room, at once or afterwards. Any room can be done again by itself. A room that lands wrong after a long loss is put right the same way.
- **Nobody waits for the phone to find the floor.** Until it does, it is taken to be held 1.5 m up; corners shown before are put right when it has.
- **The ring is above the middle of the screen**, so that the phone is tilted less.
- **Losing track is not said while a room is marked**, as marking goes on without it (the fifth try). With the phone lowered it is said after 2.5 seconds.

A recording now tells which phone made it and how many pictures a second it managed, to compare devices.

## What the page does now

The one who walked found showing a corner at the floor, and both sides of every door, a nuisance: it is for a heat map, not a building permit. The recordings show that neither is needed.

- **The ceiling's height** comes from the level surface Chrome sees overhead (`plane-detection`). It gave 2.40 m in both recordings; shown by hand it came to 2.57 and 2.43 m. Until it is found 2.40 m is taken, and corners shown before are put right when it is.
- **The path joins the rooms.** When the phone comes back on another map, the path goes on where it was lost, at the speed it had. In the recording the phone had moved 0.47 m and 0.34 m while it was lost. Each room is then turned by the little it takes to lie square to the first, and moved by at most 1 m to meet a wall it faces.
- **The motion sensor tells how far the phone turned while it was lost** (`deviceorientation`; it needs no camera). Where that and the phone's own heading differ by more than 11 degrees it is on another map. Without it the page goes by the distance alone.
- **How high the phone is** is never guessed after a loss: the floor tells.
- **Doors are where the path goes through a wall**, 0.8 m wide, or wider where it does so in places further apart than that. All four openings of the recording were found, and no others.
- **A corner shown before closes the room**, the first or a later one: in the second try all three rooms were closed by showing the first again, without being asked to.
- **Too near the ceiling** nothing can be shown, and the page asks for the phone to be held lower.

## What was tried

- **Corners someone marks.** They aim the middle of the screen at the corner. The page knows how high the floor and the ceiling are and where the phone looks, and so where the corner is.
- **Walls Chrome finds by itself** (`plane-detection`). [Chrome ships it on Android](https://groups.google.com/a/chromium.org/g/blink-dev/c/FaVm-dsox4U). They are still recorded, no longer shown.

Nearly square corners are made square afterwards.

## Still to find out

- Whether the new layout is good to use
- A whole level with the motion sensor
- Other phones and tablets: whether they find the ceiling, tell the motion sensor's readings, and lose track as often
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
