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
  const me = { p: { x: 0, y: 0, z: 0 }, q: { x: 0, y: 0, z: 0, w: 1 }, map: null, lost: false, blind: false };
  const mul = (a, b) => ({ x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y, y: a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x, z: a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w, w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z });
  // On another map everything is turned about the upright and moved.
  const as = ({ p, q }) => { const m = me.map; if (!m) return { transform: { position: { ...p }, orientation: { ...q } } };
    const c = Math.cos(m.turn), s = Math.sin(m.turn); return { transform: { position: { x: p.x * c - p.z * s + m.x, y: p.y + m.y, z: p.x * s + p.z * c + m.z }, orientation: mul({ x: 0, y: -Math.sin(m.turn / 2), z: 0, w: Math.cos(m.turn / 2) }, q) } }; };
  const wall = (x0, z0, x1, z1) => { const a = on(x0, z0), b = on(x1, z1), l = Math.hypot(b.x - a.x, b.z - a.z), yaw = -Math.atan2(b.z - a.z, b.x - a.x);
    // Its own y is out of the wall: turned a quarter about its x, which goes along it.
    const q = mul({ x: 0, y: Math.sin(yaw / 2), z: 0, w: Math.cos(yaw / 2) }, { x: Math.SQRT1_2, y: 0, z: 0, w: Math.SQRT1_2 });
    return { planeSpace: { p: { x: a.x, y: FLOOR + .5, z: a.z }, q }, polygon: [[0, 0], [l, 0], [l, -1], [0, -1]].map(([x, z]) => ({ x, y: 0, z, w: 1 })), orientation: 'vertical' }; };
  const floor = { planeSpace: { p: { x: 0, y: FLOOR, z: 0 }, q: { x: 0, y: 0, z: 0, w: 1 } }, polygon: [[-1, -1], [1, -1], [1, 1], [-1, 1]].map(([x, z]) => ({ x, y: 0, z, w: 1 })), orientation: 'horizontal' };
  const found = [floor, wall(-1, -1, 3.2, -1), wall(-1, -1, -1, 2.1)];
  // A lens whose middle isn't the picture's.
  const lens = new Float32Array([2.9, 0, 0, 0, 0, 1.45, 0, 0, .03, -.02, -1, -1, 0, 0, -.02, 0]);
  const session = Object.assign(new EventTarget(), {
    enabledFeatures: ['local', 'dom-overlay', 'plane-detection'], renderState: {}, updateRenderState: async () => {}, requestReferenceSpace: async () => ({}),
    requestAnimationFrame: then => requestAnimationFrame(time => then(time, { getViewerPose: () => me.lost ? null : { ...as(me), views: [{ projectionMatrix: lens }] }, getPose: s => as(s), detectedPlanes: me.blind ? new Set() : new Set(found) })),
    end: async () => session.dispatchEvent(new Event('end')),
  });
  Object.defineProperty(navigator, 'xr', { value: { isSessionSupported: async () => true, requestSession: async () => session } });
  window.XRWebGLLayer = class {};
  // Nobody is anywhere else from one frame to the next.
  const slowly = async step => { for (let i = 1; i <= 30; i++) { step(i / 30); await new Promise(requestAnimationFrame); } };
  let facing = { a: 0, b: 0 };
  Object.assign(window, { me, home: { on, FLOOR, CEILING,
    stand: (x, z) => { const a = { ...me.p }, b = on(x, z); return slowly(k => Object.assign(me.p, { x: a.x + (b.x - a.x) * k, z: a.z + (b.z - a.z) * k })); },
    /** Turns the phone until the middle of its picture is on this point. */
    look: (x, y, z) => { const t = on(x, z), d = { x: t.x - me.p.x, y: y - me.p.y, z: t.z - me.p.z }, was = { ...facing };
      const a = -Math.atan2(d.x, -d.z), b = Math.atan2(d.y, Math.hypot(d.x, d.z)), by = Math.atan2(Math.sin(a - was.a), Math.cos(a - was.a));
      // And the little that the lens is off.
      const e = Math.atan2(lens[8], lens[0]), g = -Math.atan2(lens[9], lens[5]), about = (k, r) => ({ x: 0, y: 0, z: 0, [k]: Math.sin(r / 2), w: Math.cos(r / 2) });
      return slowly(k => { facing = { a: was.a + by * k, b: was.b + (b - was.b) * k }; me.q = mul(mul(about('y', facing.a), about('x', facing.b)), mul(about('y', e), about('x', g))); }); } } });
});
await page.goto(address);
await page.addStyleTag({ content: '#ar { background:linear-gradient(#64748b,#475569 45%,#78716c) }' });
await page.click('#start'); await page.waitForTimeout(600);
const say = () => page.textContent('#say');
const look = async (x, y, z) => { await page.evaluate(([x, y, z]) => home.look(x, home[y], z), [x, y, z]); await page.waitForTimeout(150); };
const corner = async (x, z, y = 'FLOOR') => { await look(x, y, z); await page.click('#corner'); };
assert.equal(await say(), 'Aim at a corner of the floor.');
await corner(-1, -1); await corner(3.2, -1);
await page.screenshot({ path: join(out, '1-aim.png') });
near(await page.evaluate(() => xz(open[0], open[1])), 4.2, .03, 'first wall');
await corner(3.2, 2.1);
// A corner is drawn where the camera has it, by the browser's own sums.
const drawn = await page.evaluate(() => { home.look(2, home.FLOOR, 0.5); return new Promise(done => setTimeout(() => {
  const { x, y, z, w } = me.q, turn = 2 * Math.acos(w) * 180 / Math.PI, view = new DOMMatrix().translate(me.p.x, me.p.y, me.p.z).rotateAxisAngle(x, y, z, turn).inverse();
  const c = open[2], p = new DOMMatrix([...cam.lens]).multiply(view).transformPoint(new DOMPoint(c.x, floor, c.z)), v = lensed(seen({ x: c.x, y: floor, z: c.z }));
  done([p.x / p.w - v[0], p.y / p.w - v[1]]);
}, 900)); });
near(drawn[0], 0, .002, 'drawn across'); near(drawn[1], 0, .002, 'drawn down');
// A wardrobe is in the way of the last one.
await look(3.2, 'CEILING', 2.1); await page.click('#up'); await page.waitForTimeout(100); assert.match(await say(), /straight above/); await page.click('#corner');
near(await page.evaluate(() => ceiling - floor), 2.5, .03, 'ceiling');
await corner(-1, 2.1, 'CEILING'); await look(1, 'FLOOR', -1);
await page.screenshot({ path: join(out, '2-room.png') });
await page.click('#close'); await page.waitForTimeout(100); assert.match(await say(), /Room 1 is done/);
// The next room, and the phone's map flips on the way.
await page.evaluate(() => home.stand(1, 3.5)); await page.waitForTimeout(300);
await page.evaluate(() => { me.map = { turn: 1.4, x: 3, y: .1, z: -5 }; }); await page.waitForTimeout(300);
for (const [x, z] of [[-1, 2.25], [1.5, 2.25], [1.5, 3.4], [3.2, 3.4], [3.2, 5.5]]) await corner(x, z);
await page.evaluate(() => { me.lost = true; }); await page.waitForTimeout(200); assert.match(await say(), /back at where/); await page.screenshot({ path: join(out, '3-lost.png') });
await page.evaluate(() => { me.lost = false; }); await page.waitForTimeout(200);
await corner(9, 9); await page.click('#undo'); await corner(-1, 5.5);
await page.screenshot({ path: join(out, '4-second.png') });
await page.click('#close'); await page.click('#finish'); await page.waitForSelector('#results:visible');
const plans = await page.evaluate(() => squared(log.rooms).rooms.map(r => r.map((a, i) => xz(a, r[(i + 1) % r.length]))));
[[4.2, 3.1, 4.2, 3.1], [2.5, 1.15, 1.7, 2.1, 4.2, 3.25]].forEach((w, r) => w.forEach((l, i) => near(plans[r][i], l, .05, `room ${r + 1}, wall ${i + 1}`)));
// How the two lie to each other: the jump between them was undone.
const gap = await page.evaluate(() => { const [a, b] = squared(log.rooms).rooms, w = (r, k) => r.map(p => p[k]); return { across: Math.min(...w(b, 'x')) - Math.min(...w(a, 'x')), down: Math.min(...w(b, 'z')) - Math.max(...w(a, 'z')), flips: log.events.filter(e => e.what === 'flip').length, turn: squared(log.rooms).turn * 180 / Math.PI }; });
assert.equal(gap.flips, 1); near(gap.turn, 20, .5, 'turn'); near(gap.across, 0, .06, 'across'); near(gap.down, .15, .06, 'down');
const its = await page.evaluate(() => merged(log.walls).map(w => xz(w.a, w.b)).sort());
assert.equal(its.length, 2, `walls it found: ${its}`); near(its[0], 3.1, .05, 'its wall'); near(its[1], 4.2, .05, 'its wall');
await page.screenshot({ path: join(out, '5-results.png'), fullPage: true });
await page.click('#send'); await page.waitForFunction(() => document.querySelector('#sent').textContent === 'Sent.');
await page.reload(); await page.waitForSelector('#results:visible');
for (const [, url, body] of asked) { assert.ok(url.startsWith(address), url); assert.ok(!body.includes('data:image')); }
assert.deepEqual(faults.filter(f => !/favicon/.test(f)), []);
console.log(JSON.stringify({ plans: plans.map(p => p.map(l => +l.toFixed(3))), its })); await browser.close(); console.log('All passed.');
