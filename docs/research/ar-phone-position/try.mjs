// Tries the page in Chromium with Meta's WebXR emulator (npm `iwer`), which knows nothing of this page.
//   node try.mjs <https address> <iwer.min.js> <playwright's folder> <folder for pictures>
// It proves the page's sums and wording. What ARCore does on a phone it can't tell.
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { join } from 'node:path';
const [address, iwer, playwright, out] = process.argv.slice(2);
const { chromium } = createRequire(import.meta.url)(playwright);
const near = (a, b, by, what) => assert.ok(Math.abs(a - b) <= by, `${what}: ${a}, expected ${b}`);

const browser = await chromium.launch({ channel: 'chromium', args: ['--disable-gpu-sandbox'] });
const phone = { viewport: { width: 412, height: 870 }, deviceScaleFactor: 2, hasTouch: true, isMobile: true };

// 1. No certificate is excused here: the warning is clicked through by hand, as on the phone.
{
  const page = await (await browser.newContext(phone)).newPage();
  const refused = await page.goto(address).catch(e => e.message);
  assert.match(String(refused), /ERR_CERT_AUTHORITY_INVALID/);
  await page.click('#details-button'); await page.click('#proceed-link');
  await page.waitForSelector('#facts tr');
  await page.waitForFunction(() => document.querySelector('#verdict').textContent !== 'Checking…');
  console.log('clicked through:', await page.evaluate(async () => ({ isSecureContext, xr: 'xr' in navigator, ar: await navigator.xr?.isSessionSupported('immersive-ar') })), '|', await page.textContent('#verdict'));
  assert.equal(await page.evaluate(() => isSecureContext), true);
  await page.screenshot({ path: join(out, '1-no-ar.png') });
}

// 2. A walk with the emulator.
const context = await browser.newContext({ ...phone, ignoreHTTPSErrors: true });
const page = await context.newPage();
const faults = [], posts = [];
page.on('pageerror', e => faults.push(e.message)); page.on('console', m => m.type() === 'error' && faults.push(m.text()));
page.on('request', r => { if (!r.url().startsWith('blob:')) posts.push([r.method(), r.url(), r.postData()]); });
await page.addInitScript({ path: iwer });
await page.addInitScript(() => {
  const d = window.device = new IWER.XRDevice(IWER.metaQuest3); d.installRuntime(); d.position.set(0, 1.4, 0);
  let viewer = false;   // the emulator finds the viewer with getPose too
  const real = XRFrame.prototype.getViewerPose;
  XRFrame.prototype.getViewerPose = function (s) { if (window.blind) return null; viewer = true; try { return real.call(this, s); } finally { viewer = false; } };
  // ARCore corrects its map: every anchor moves `fix` metres along x, the phone's own position does not.
  window.fix = 0; const pose = XRFrame.prototype.getPose;
  XRFrame.prototype.getPose = function (s, b) { const a = pose.call(this, s, b), p = a.transform.position; return { transform: new XRRigidTransform({ x: p.x + (viewer ? 0 : window.fix), y: p.y, z: p.z }, a.transform.orientation) }; };
  const ask = navigator.xr.requestSession.bind(navigator.xr);
  navigator.xr.requestSession = (...a) => window.refuse ? Promise.reject(new DOMException('no', window.refuse)) : ask(...a);
  // To (x, y, z) in a straight line at walking pace times four, looking the way it goes.
  let facing = 0;
  const face = to => new Promise(done => { const by = Math.atan2(Math.sin(to - facing), Math.cos(to - facing)), n = Math.ceil(Math.abs(by) / 0.08), from = facing; let i = 0; facing = to;
    const turn = () => { if (i++ >= n) return done(); const a = from + by * i / n; d.quaternion.set(0, Math.sin(a / 2), 0, Math.cos(a / 2)); requestAnimationFrame(turn); }; turn(); });
  window.face = face;
  window.go = async (x, y, z) => { const q = d.position; if (Math.hypot(x - q.x, z - q.z) > .1) await face(Math.atan2(-(x - q.x), -(z - q.z))); return new Promise(done => {
    const p = d.position, a = { x: p.x, y: p.y, z: p.z }, n = Math.max(1, Math.ceil(Math.hypot(x - a.x, y - a.y, z - a.z) / 0.08)); let i = 0;
    const step = () => { i++; p.set(a.x + (x - a.x) * i / n, a.y + (y - a.y) * i / n, a.z + (z - a.z) * i / n); i < n ? requestAnimationFrame(step) : setTimeout(done, 150); }; step();
  }); };
});
await page.goto(address);
// The emulator has no DOM overlay: its picture would lie on top of the page's buttons.
await page.addStyleTag({ content: '[data-webxr_runtime] { display:none !important }' });
await page.waitForFunction(() => /Choose a floor plan/.test(document.querySelector('#verdict').textContent));
assert.equal(await page.isDisabled('#start'), true);

// The plan: 1000 x 800 pixels at 80 pixels a metre, so 12.5 m wide, and turned 90 degrees from where the phone started.
const png = await page.evaluate(() => { const c = document.createElement('canvas'); c.width = 1000; c.height = 800; const x = c.getContext('2d'); x.fillStyle = '#fff'; x.fillRect(0, 0, 1000, 800); x.lineWidth = 8; x.strokeRect(100, 100, 800, 600); x.strokeRect(100, 100, 400, 300); return c.toDataURL().split(',')[1]; });
await page.setInputFiles('#file', { name: 'plan.png', mimeType: 'image/png', buffer: Buffer.from(png, 'base64') });
await page.waitForSelector('#thumb:visible');
await page.evaluate(() => { window.refuse = 'NotAllowedError'; }); await page.click('#start');
await page.waitForFunction(() => /not allowed/.test(document.querySelector('#verdict').textContent));
await page.evaluate(() => { window.refuse = null; });

const onPlan = (x, z) => ({ x: 300 - 80 * z, y: 300 + 80 * x });
const tap = async (x, z) => { const a = onPlan(x, z), b = await page.evaluate(a => { const v = view, r = map.width / map.clientWidth, m = map.getBoundingClientRect(); return { x: m.left + (v.x + a.x * v.k) / r, y: m.top + (v.y + a.y * v.k) / r }; }, a); await page.touchscreen.tap(b.x, b.y); };
const go = (...a) => page.evaluate(a => window.go(...a), a);
const press = async id => { await page.click(id); await page.waitForTimeout(200); };

await page.click('#start');
await page.waitForFunction(() => document.querySelector('#state').textContent === 'Tracking');
const here = async (x, z) => { if (x != null) await tap(x, z); await press('#here'); };
assert.equal(await page.isDisabled('#here'), true);                      // nothing tapped yet
await here(0, 0);
await go(1, 1.4, 0); await here(1, 0); assert.match(await page.textContent('#note'), /Too close/);
await go(4, 1.4, 0); await here(4, 0);
near(await page.evaluate(() => log.planWidth), 12.5, 0.2, 'plan width');
await go(4, 1.4, -3); await here(4, -2);                                 // the finger says 1 m from where the dot is
near(await page.evaluate(() => log.checks[0].off), 1, 0.06, 'dot check');
await page.screenshot({ path: join(out, '2-low.png') });
await page.evaluate(() => { window.blind = true; }); await page.waitForTimeout(900);
assert.match(await page.textContent('#state'), /Lost track .*no position/); assert.equal(await page.isDisabled('#here'), true);
await page.screenshot({ path: join(out, '3-lost.png') });
await page.evaluate(() => { device.position.set(4, 1.4, -3.5); window.blind = false; }); await page.waitForTimeout(300);
await here(4, -3.5);
await page.evaluate(() => device.position.set(2, 1.4, -3.5)); await page.waitForTimeout(1500);   // dark: the map jumps 2 m in one frame
await here(2, -3.5); await press('#skip');
await go(1, 4.1, -3.5); near(parseFloat((await page.textContent('#nUp')).slice(1)), 2.7, 0.02, 'height'); await here();
await go(1, 1.4, -3.5); await here(); await go(0.3, 1.4, 0.4);          // back, half a metre off
await page.evaluate(async () => { await face(0.2); window.fix = 0.3; }); await page.waitForTimeout(200);
await page.screenshot({ path: join(out, '4-back.png') }); await here();
await page.waitForSelector('#results:visible');
const walk = await page.evaluate(() => log);
assert.deepEqual(walk.checks.map(c => c.step), ['Room', 'Low', 'Dark']); near(walk.checks[1].off, 0, 0.06, 'check'); 
assert.equal(walk.loops[0].anchored, true); near(walk.loops[0].off, 0.4, 0.01, 'off'); near(walk.loops[0].bare, 0.5, 0.01, 'off without anchor'); near(walk.loops[0].plan.off, 0.4, 0.06, 'off on the plan');
near(walk.walked, 4 + 3 + 1 + 3.96, 0.2, 'walked');                     // straight down counts as height only, a jump not at all
assert.equal(walk.losses, 1); assert.equal(walk.conds.Low.lost, 1); near(walk.conds.Low.longest, 1, 0.5, 'longest'); near(walk.conds.Low.shift, 0.5, 0.01, 'shift');
assert.equal(walk.jumps.length, 1); near(walk.jumps[0].shift, 2, 0.01, 'jump'); assert.ok(walk.jumps[0].frames.length > 60);
assert.deepEqual(walk.heights.map(h => h.up), [2.7, 0]);
assert.ok(walk.events.some(e => e.what === 'anchor' && Math.abs(e.at[0] - 0.3) < 0.01));
await page.screenshot({ path: join(out, '5-results.png'), fullPage: true });

await page.click('#send'); await page.waitForFunction(() => document.querySelector('#sent').textContent === 'Sent.');
await page.reload(); await page.waitForSelector('#results:visible');     // kept over a reload
await page.waitForTimeout(200);
for (const [method, url, body] of posts) { assert.ok(url.startsWith(address), url); assert.ok(!(body ?? '').includes('data:image') && !(body ?? '').includes('plan.png')); if (method === 'POST') assert.ok(body.length < 200_000); }
assert.deepEqual(faults.filter(f => !/favicon/.test(f)), []);
console.log('walk:', JSON.stringify({ features: walk.features, loops: walk.loops, checks: walk.checks, planWidth: walk.planWidth, jumps: walk.jumps.map(j => j.shift), heights: walk.heights }));
console.log('requests:', posts.map(p => p.slice(0, 2).join(' ')).join(', '));
await browser.close(); console.log('All passed.');
