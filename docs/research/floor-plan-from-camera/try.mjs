// Tries the page in Chromium with a stand-in for a phone's AR, in a made-up home of two rooms.
//   node try.mjs <https address> <playwright's folder> <folder for pictures>
// It proves the page's sums and wording. What ARCore does on a phone it can't tell.
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { join } from 'node:path';
const [address, playwright, out] = process.argv.slice(2);
const { chromium } = createRequire(import.meta.url)(playwright);
const near = (a, b, by, what) => assert.ok(Math.abs(a - b) <= by, `${what}: ${a}, expected ${b}`);
const browser = await chromium.launch({ args: ['--enable-unsafe-swiftshader'], env: { ...process.env, DISPLAY: undefined } });
const context = await browser.newContext({ viewport: { width: 412, height: 870 }, deviceScaleFactor: 2, hasTouch: true, isMobile: true, ignoreHTTPSErrors: true });
const page = await context.newPage();
const faults = [], asked = [];
process.on('exit', code => code && console.log('faults:', faults));
page.on('pageerror', e => faults.push(e.message)); page.on('console', m => m.type() === 'error' && faults.push(m.text()));
page.on('request', r => { if (!r.url().startsWith('blob:')) asked.push([r.method(), r.url(), r.postData() ?? '']); });
await page.addInitScript(() => {
  // The home lies 20 degrees askew of how the phone began, its floor 1.4 m below and its ceiling 2.5 m above that.
  const A = 20 * Math.PI / 180, on = (x, z) => ({ x: x * Math.cos(A) - z * Math.sin(A), z: x * Math.sin(A) + z * Math.cos(A) });
  const FLOOR = -1.4, CEILING = 1.1;
  const me = { p: { x: 0, y: 0, z: 0 }, q: { x: 0, y: 0, z: 0, w: 1 }, map: null, lost: false, seen: false };
  const mul = (a, b) => ({ x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y, y: a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x, z: a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w, w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z });
  // On another map everything is turned about the upright and moved.
  const as = ({ p, q }) => { const m = me.map; if (!m) return { transform: { position: { ...p }, orientation: { ...q } } };
    const c = Math.cos(m.turn), s = Math.sin(m.turn); return { transform: { position: { x: p.x * c - p.z * s + m.x, y: p.y + m.y, z: p.x * s + p.z * c + m.z }, orientation: mul({ x: 0, y: -Math.sin(m.turn / 2), z: 0, w: Math.cos(m.turn / 2) }, q) } }; };
  const wall = (x0, z0, x1, z1) => { const a = on(x0, z0), b = on(x1, z1), l = Math.hypot(b.x - a.x, b.z - a.z), yaw = -Math.atan2(b.z - a.z, b.x - a.x);
    // Its own y is out of the wall: turned a quarter about its x, which goes along it.
    const q = mul({ x: 0, y: Math.sin(yaw / 2), z: 0, w: Math.cos(yaw / 2) }, { x: Math.SQRT1_2, y: 0, z: 0, w: Math.SQRT1_2 });
    return { planeSpace: { p: { x: a.x, y: FLOOR + .5, z: a.z }, q }, polygon: [[0, 0], [l, 0], [l, -1], [0, -1]].map(([x, z]) => ({ x, y: 0, z, w: 1 })), orientation: 'vertical' }; };
  const floor = { planeSpace: { p: { x: 0, y: FLOOR, z: 0 }, q: { x: 0, y: 0, z: 0, w: 1 } }, polygon: [[-1, -1], [1, -1], [1, 1], [-1, 1]].map(([x, z]) => ({ x, y: 0, z, w: 1 })), orientation: 'horizontal' };
  // The ceiling is a little lower than most, and isn't found until later.
  const ceiling = { planeSpace: { p: { x: 0, y: CEILING, z: 0 }, q: { x: 1, y: 0, z: 0, w: 0 } }, polygon: floor.polygon, orientation: 'horizontal' };
  const found = [floor, wall(-1, -1, 3.2, -1), wall(-1, -1, -1, 2.1)];
  // A lens whose middle isn't the picture's.
  const lens = new Float32Array([2.9, 0, 0, 0, 0, 1.45, 0, 0, .03, -.02, -1, -1, 0, 0, -.02, 0]);
  const session = Object.assign(new EventTarget(), {
    enabledFeatures: ['local', 'dom-overlay', 'plane-detection'], renderState: {}, updateRenderState: async () => {}, requestReferenceSpace: async () => ({}),
    requestAnimationFrame: then => requestAnimationFrame(time => then(time, { getViewerPose: () => me.lost ? null : { ...as(me), views: [{ projectionMatrix: lens }] }, getPose: s => as(s), detectedPlanes: new Set(me.seen ? [...found, ceiling] : found) })),
    end: async () => session.dispatchEvent(new Event('end')),
  });
  // The motion sensor goes on whatever the camera does. Its z is up, and it began elsewhere.
  setInterval(() => {
    const { x, y, z, w } = mul({ x: 0, y: 0, z: Math.sin(.4), w: Math.cos(.4) }, mul({ x: Math.SQRT1_2, y: 0, z: 0, w: Math.SQRT1_2 }, me.q)), deg = 180 / Math.PI;
    dispatchEvent(new DeviceOrientationEvent('deviceorientation', { alpha: Math.atan2(-2 * (x * y - w * z), 1 - 2 * (x * x + z * z)) * deg, beta: Math.asin(2 * (y * z + w * x)) * deg, gamma: Math.atan2(-2 * (x * z - w * y), 1 - 2 * (x * x + y * y)) * deg }));
  }, 16);
  Object.defineProperty(navigator, 'xr', { value: { isSessionSupported: async () => true, requestSession: async () => session } });
  window.XRWebGLLayer = class {};
  // Nobody is anywhere else from one frame to the next.
  const slowly = async step => { for (let i = 1; i <= 30; i++) { step(i / 30); await new Promise(requestAnimationFrame); } };
  // They hold the phone in front of them, so it moves as they turn. What the phone says of that may be wrong: `drift`.
  let facing = { a: 0, b: 0 }; const feet = { x: 0, z: .25 };
  const held = a => { me.p.x = feet.x - .25 * Math.sin(a); me.p.z = feet.z - .25 * Math.cos(a); };
  Object.assign(window, { me, home: { on, FLOOR, CEILING,
    feet, stand: (x, z) => { const a = { ...feet }, b = on(x, z); return slowly(k => { Object.assign(feet, { x: a.x + (b.x - a.x) * k, z: a.z + (b.z - a.z) * k }); held(facing.a); }); },
    /** Turns the phone until the middle of its picture is on this point. */
    look: (x, y, z) => { const t = on(x, z), was = { ...facing }; let d, a = was.a;
      for (let i = 0; i < 40; i++) { d = { x: t.x - feet.x + .25 * Math.sin(a), y: y - me.p.y, z: t.z - feet.z + .25 * Math.cos(a) }; a = -Math.atan2(d.x, -d.z); }
      const b = Math.atan2(d.y, Math.hypot(d.x, d.z)), by = Math.atan2(Math.sin(a - was.a), Math.cos(a - was.a));
      // And by how far the ring is from the middle, and the lens off.
      const up = (1 - 2 * AIM + lens[9]) / lens[5], e = Math.atan2(lens[8] / lens[0], Math.hypot(1, up)), g = -Math.atan(up), about = (k, r) => ({ x: 0, y: 0, z: 0, [k]: Math.sin(r / 2), w: Math.cos(r / 2) });
      return slowly(k => { facing = { a: was.a + by * k, b: was.b + (b - was.b) * k }; held(facing.a); me.q = mul(mul(about('y', facing.a), about('x', facing.b)), mul(about('y', e), about('x', g))); }); } } });
});
await page.goto(address);
await page.addStyleTag({ content: '#ar { background:linear-gradient(#64748b,#475569 45%,#78716c) }' });
await page.click('#start'); await page.waitForTimeout(600);
const say = async () => { await page.waitForTimeout(100); return page.textContent('#say'); };
const look = async (x, y, z) => { await page.evaluate(([x, y, z]) => home.look(x, home[y], z), [x, y, z]); await page.waitForTimeout(150); };
const mark = async (x, z) => { await look(x, 'CEILING', z); await page.click('#corner'); };
assert.equal(await say(), 'Aim at a corner, up at the ceiling.');
await mark(-1, -1); assert.equal(await say(), 'Next corner.'); await mark(3.2, -1);
assert.ok(Math.abs(await page.evaluate(() => xz(open[0], open[1])) - 4.2) > .2, 'wrong until the ceiling is found');
await page.evaluate(() => { me.seen = true; }); await page.waitForTimeout(600);
near(await page.evaluate(() => ceiling - floor), 2.5, .01, 'ceiling'); near(await page.evaluate(() => xz(open[0], open[1])), 4.2, .03, 'first wall, put right');
await mark(3.2, 2.1); await page.click('#undo'); await mark(3.2, 2.1);
// A corner is drawn where the camera has it, by the browser's own sums.
const drawn = await page.evaluate(() => { home.look(2, home.CEILING, 2); return new Promise(done => setTimeout(() => {
  const { x, y, z, w } = me.q, turn = 2 * Math.acos(w) * 180 / Math.PI, view = new DOMMatrix().translate(me.p.x, me.p.y, me.p.z).rotateAxisAngle(x, y, z, turn).inverse();
  const c = open[2], p = new DOMMatrix([...cam.lens]).multiply(view).transformPoint(new DOMPoint(c.x, ceiling, c.z)), v = lensed(seen({ x: c.x, y: ceiling, z: c.z }));
  done([p.x / p.w - v[0], p.y / p.w - v[1]]);
}, 900)); });
near(drawn[0], 0, .002, 'drawn across'); near(drawn[1], 0, .002, 'drawn down');
await look(-.6, 'CEILING', 2); await page.waitForTimeout(500); await page.screenshot({ path: join(out, '1-aim.png') });
await mark(-1, 2.1); await look(-1, 'CEILING', -1); assert.equal(await say(), 'The room is complete.'); await page.waitForTimeout(500); await page.screenshot({ path: join(out, '2-close.png') });
await page.click('#corner'); assert.match(await say(), /Drag what is off/); await page.waitForTimeout(1200); await page.screenshot({ path: join(out, '3-room.png') });
// Through the door, and on the way the phone loses track, and comes back a metre off and turned by a quarter or so.
await page.evaluate(() => home.stand(.9, 1)); await page.evaluate(() => home.stand(.9, 2.1)); await page.evaluate(() => home.stand(.9, 3.2)); await page.waitForTimeout(900); await page.evaluate(() => { me.lost = true; });
// The room is let go, and nothing is said of the loss while the phone is lowered, unless it lasts.
await page.waitForTimeout(400); assert.equal(await say(), 'Walk to the next room.'); await page.screenshot({ path: join(out, '3-walk.png') });
// Meanwhile whoever holds it turns round.
await look(3.2, 'CEILING', 5.5);
await page.evaluate(() => { const { x, z } = me.p, c = Math.cos(1.4), s = Math.sin(1.4); me.map = { turn: 1.4, x: x + 1 - (x * c - z * s), y: .1, z: z - (x * s + z * c) }; me.lost = false; }); await page.waitForTimeout(1800);
await page.click('#next'); await page.waitForTimeout(500);
// Nothing of the room that is done is seen through the walls.
await look(1, 'CEILING', 0); assert.ok(await page.evaluate(() => { const c = document.getElementById('view'), x = c.getContext('2d'), part = c.width * .4; return [0, c.width - part].every(from => x.getImageData(from, 0, part, c.height).data.every(v => !v)); }), 'only what is aimed at is drawn');
await mark(-1, 2.23); for (const [x, z] of [[1.5, 2.23], [1.5, 3.4], [3.2, 3.4], [3.2, 5.5]]) await mark(x, z);
await page.waitForTimeout(500); await page.screenshot({ path: join(out, '4-second.png') });
await page.evaluate(() => { me.lost = true; }); await page.waitForTimeout(300); assert.equal(await say(), 'Next corner.'); await page.waitForTimeout(700); assert.equal(await say(), 'Next corner.'); assert.ok(await page.evaluate(() => !!stand && !!aimed), 'goes on without the camera'); await page.evaluate(() => { me.lost = false; });
await mark(-1, 5.5); await look(-1, 'CEILING', 2.23); await page.click('#corner'); await page.waitForTimeout(300);
const home = await page.evaluate(() => ({ rooms: placed, doors, breaks: breaks.length, whole: joined(log).rooms }));
assert.deepEqual(home.whole, home.rooms);
const plans = home.rooms.map(r => r.map((a, i) => Math.hypot(a.x - r[(i + 1) % r.length].x, a.z - r[(i + 1) % r.length].z)));
[[4.2, 3.1, 4.2, 3.1], [2.5, 1.17, 1.7, 2.1, 4.2, 3.27]].forEach((w, r) => w.forEach((l, i) => near(plans[r][i], l, .06, `room ${r + 1}, wall ${i + 1}`)));
const [a, b] = home.rooms, least = (r, k) => Math.min(...r.map(p => p[k])), most = (r, k) => Math.max(...r.map(p => p[k]));
assert.equal(home.breaks, 2); near(least(b, 'x') - least(a, 'x'), 0, .1, 'across'); near(least(b, 'z') - most(a, 'z'), .13, .02, 'down');
// The door is where the phone went, in both rooms, which they hold to one side as they go through.
assert.deepEqual(home.doors.map(d => [d.room, d.side]), [[0, 2], [1, 0]]);
near((1 - (home.doors[0].from + home.doors[0].to) / 2) * 4.2, 1.9, .25, 'door'); near((home.doors[1].from + home.doors[1].to) / 2 * 2.5, 1.9, .25, 'the same door');
// By hand: a corner takes its two walls along, and a room goes as a whole, with whoever is in it.
const on = (id, p) => page.evaluate(([id, p]) => { const c = document.getElementById(id), b = c.getBoundingClientRect(), v = eyes.get(c); return [b.left + v.cx + (p.x - v.x) * v.k, b.top + v.cy + (p.z - v.z) * v.k, v.k]; }, [id, p]);
const drag = async (id, p, dx, dz) => { await page.waitForTimeout(1200); const [x, y, k] = await on(id, p); await page.mouse.move(x, y); await page.mouse.down(); await page.mouse.move(x + dx * k, y + dz * k, { steps: 6 }); await page.mouse.up(); };
const rooms = () => page.evaluate(() => structuredClone(log.placed));
await drag('map', b[4], .5, .3); let now = await rooms();
near(now[1][4].x - b[4].x, .5, .03, 'corner across'); near(now[1][4].z - b[4].z, .3, .03, 'corner down'); near(now[1][3].x - b[3].x, .5, .03, 'its wall'); near(now[1][3].z, b[3].z, 1e-6, 'its wall stays'); near(now[1][5].z - b[5].z, .3, .03, 'the other wall'); assert.deepEqual(now[0], a);
const you = () => page.evaluate(() => put(cam.p, chain.at(-1).by)), before = await you(), middle = { x: b[0].x + .6, z: b[4].z - .6 }, was = now;
await drag('map', middle, -.4, .2); now = await rooms(); near(now[1][0].x - was[1][0].x, -.4, .03, 'room across'); near((await you()).x - before.x, -.4, .03, 'and who is in it');
await page.waitForTimeout(1200); await page.screenshot({ path: join(out, '5-dragged.png') });
// A room is done again by itself.
await page.click('#redo'); assert.equal((await rooms()).length, 1); assert.equal(await say(), 'Aim at a corner, up at the ceiling.');
for (const [x, z] of [[-1, 2.23], [1.5, 2.23], [1.5, 3.4], [3.2, 3.4], [3.2, 5.5], [-1, 5.5], [-1, 2.23]]) await mark(x, z);
await page.waitForTimeout(300); now = await rooms(); assert.equal(now.length, 2); near(least(now[1], 'z') - most(now[0], 'z'), .13, .45, 'again'); near(now[1][1].x - now[1][0].x, 2.5, .06, 'again as wide');
// A dark room: track is lost between two corners, comes back on another map, and then drifts while they only turn.
await page.click('#next'); await page.waitForTimeout(300);
await page.evaluate(() => home.stand(5, 1)); for (const [x, z] of [[3.33, -1], [6, -1]]) await mark(x, z);
await page.evaluate(() => { me.lost = true; }); await page.waitForTimeout(500); assert.equal(await say(), 'Next corner.'); await mark(6, 2.1);
await page.screenshot({ path: join(out, '7-dark.png') });
await page.evaluate(() => { me.map = { turn: -.9, x: 2, y: -.4, z: 1 }; me.lost = false; me.drifting = setInterval(() => { me.map.x += .003; me.map.y += .002; }, 20); });
await page.waitForTimeout(3000); await mark(4.5, 2.1);
let dark = await page.evaluate(() => open.map(c => ({ x: c.x, z: c.z }))); const long = i => Math.hypot(dark[i].x - dark[i + 1].x, dark[i].z - dark[i + 1].z);
near(long(0), 2.67, .06, 'before'); near(long(1), 3.1, .1, 'in the dark'); near(long(2), 1.5, .1, 'while it drifts');
await page.evaluate(() => clearInterval(me.drifting));
// Who walks is followed.
const went = await page.evaluate(() => ({ x: stand.x, z: stand.z })); await page.evaluate(() => home.stand(5, .2)); await page.evaluate(() => home.stand(5, -.5)); await page.waitForTimeout(1300);
near(await page.evaluate(w => Math.hypot(stand.x - w.x, stand.z - w.z), went), 1.5, .15, 'walked');
// And who took a step that wasn't seen puts the lines back by the last corner.
await page.evaluate(() => { const f = home.on(.5, 0); stand.x += f.x; stand.z += f.z; }); await look(4.5, 'CEILING', 2.1); await page.click('#off'); assert.match(await say(), /marked last/); await page.waitForTimeout(600); await page.screenshot({ path: join(out, '8-off.png') });
await page.click('#corner'); await mark(4.5, 1); dark = await page.evaluate(() => open.map(c => ({ x: c.x, z: c.z }))); near(long(3), 1.1, .12, 'after the lines are put back');
await mark(3.33, 1); await look(3.33, 'CEILING', -1); assert.equal(await say(), 'The room is complete.'); await page.click('#corner');
await page.click('#redo'); await page.click('#undo'); await page.click('#finish'); await page.waitForSelector('#results:visible'); await page.waitForTimeout(600);
// And afterwards too: a tap chooses a room, and what is dragged is kept.
const [cx, cy] = await on('mine', { x: a[0].x + 1, z: a[0].z + 1 }); await page.mouse.click(cx, cy); assert.equal(await page.evaluate(() => chosen), 0);
const last = (await rooms())[0]; await drag('mine', last[0], -.3, 0); near((await rooms())[0][0].x - last[0].x, -.3, .03, 'afterwards');
await page.mouse.click(30, (await page.locator('#mine').boundingBox()).y + 12); await page.waitForTimeout(1200);
await page.screenshot({ path: join(out, '6-results.png'), fullPage: true });
await page.click('#send'); await page.waitForFunction(() => document.querySelector('#sent').textContent === 'Sent.');
await page.reload(); await page.waitForSelector('#results:visible');
for (const [, url, body] of asked) { assert.ok(url.startsWith(address), url); assert.ok(!body.includes('data:image')); }
assert.deepEqual(faults.filter(f => !/favicon/.test(f)), []);
console.log(JSON.stringify({ plans: plans.map(p => p.map(l => +l.toFixed(3))), doors: home.doors })); await browser.close(); console.log('All passed.');
