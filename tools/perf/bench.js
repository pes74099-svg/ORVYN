// ORVYN vs Chrome vs Firefox — performance benchmark (Stage 1, measurement only).
//
// Method: every browser runs with its own throw-away profile under D:\build\perf,
// is driven by real keyboard input (SendInput via PerfInput.exe) and is measured
// with the same signals for all three:
//   * a local HTTP server hands out probe pages that beacon back on window.load,
//   * tab switches are observed through visibilitychange beacons,
//   * external page paint is observed through CopyFromScreen pixel diff,
//   * memory/CPU come from the process tree (by root PID, engine processes only).
//
// Usage:
//   node tools/perf/bench.js --browser orvyn|chrome|firefox [--runs 10] [--stages startup,tabs]
//
// Output: D:\build\perf\results\<browser>.json (raw per-run samples).

const http = require('http');
const fs = require('fs');
const path = require('path');
const os = require('os');
const { spawn, spawnSync } = require('child_process');

const WORK = 'D:\\build\\perf';
const BIN = path.join(WORK, 'bin', 'PerfInput.exe');
const PORT = 9471;
const BASE = `http://127.0.0.1:${PORT}`;
const CORES = os.cpus().length;

const argv = process.argv.slice(2);
function arg(name, def) {
  const i = argv.indexOf('--' + name);
  return i >= 0 && argv[i + 1] ? argv[i + 1] : def;
}
const BROWSER = arg('browser', 'orvyn');
const RUNS = Number(arg('runs', '10'));
const STAGES = arg('stages', 'startup,tabs').split(',');
const WARMUP = Number(arg('warmup', '1'));

const EXE = {
  orvyn: 'D:\\build\\rustbrowser\\x86_64-pc-windows-gnu\\release\\orvyn.exe',
  chrome: 'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe',
  firefox: 'C:\\Program Files\\Mozilla Firefox\\firefox.exe',
};
const PROC_FILTER = {
  orvyn: 'orvyn.exe,msedgewebview2.exe',
  chrome: 'chrome.exe',
  firefox: 'firefox.exe',
};
const WIN_W = 1280;
const WIN_H = 860;

// ---------------------------------------------------------------- helpers

function helper(args, timeoutMs) {
  const r = spawnSync(BIN, args, { encoding: 'utf8', timeout: timeoutMs || 120000, maxBuffer: 8 << 20 });
  const out = (r.stdout || '').trim();
  const line = out.split(/\r?\n/).filter(Boolean).pop() || '';
  try { return JSON.parse(line); } catch (e) { return { ok: false, raw: out + (r.stderr || '') }; }
}

// Async variant: keeps the event loop free so beacon timestamps are taken
// immediately instead of after a blocking child process has finished.
function helperAsync(args, timeoutMs) {
  return new Promise(resolve => {
    const c = spawn(BIN, args);
    let out = '';
    let done = false;
    const finish = () => {
      if (done) return;
      done = true;
      const line = out.trim().split(/\r?\n/).filter(Boolean).pop() || '';
      try { resolve(JSON.parse(line)); } catch (e) { resolve({ ok: false, raw: out }); }
    };
    const timer = setTimeout(() => { try { c.kill(); } catch (e) {} finish(); }, timeoutMs || 120000);
    c.stdout.on('data', d => { out += d.toString(); });
    c.on('error', () => { clearTimeout(timer); finish(); });
    c.on('close', () => { clearTimeout(timer); finish(); });
  });
}

function sleep(ms) { return new Promise(r => setTimeout(r, ms)); }

function rmrf(dir) {
  for (let i = 0; i < 8; i++) {
    try { fs.rmSync(dir, { recursive: true, force: true }); return; }
    catch (e) { spawnSync('powershell', ['-NoProfile', '-Command', `Start-Sleep -Milliseconds 150`]); }
  }
  fs.rmSync(dir, { recursive: true, force: true });
}

function median(a) {
  if (!a.length) return null;
  const s = a.slice().sort((x, y) => x - y);
  const m = s.length >> 1;
  return s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2;
}
function round(v, d) { if (v === null || v === undefined || !isFinite(v)) return null; const f = Math.pow(10, d === undefined ? 1 : d); return Math.round(v * f) / f; }

// ---------------------------------------------------------------- test server

const beacons = [];
const beaconWaiters = [];

function onBeacon(pred, timeoutMs) {
  for (let i = 0; i < beacons.length; i++) if (pred(beacons[i])) return Promise.resolve(beacons[i]);
  return new Promise((resolve, reject) => {
    const w = { pred, resolve, timer: null };
    w.timer = setTimeout(() => {
      const idx = beaconWaiters.indexOf(w);
      if (idx >= 0) beaconWaiters.splice(idx, 1);
      reject(new Error('beacon timeout'));
    }, timeoutMs || 30000);
    beaconWaiters.push(w);
  });
}

const PNG_1PX = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
  'base64'
);

function probeHtml() {
  return `<!doctype html><html><head><meta charset="utf-8"><title>probe</title>
<style>html,body{margin:0;height:100%;background:#101014;color:#dedede;font:16px/1.4 sans-serif}
h1{margin:24px;font-size:22px}p{margin:24px;max-width:60ch}</style></head>
<body><h1>probe</h1><p>Local measurement page. Nothing to see here.</p>
<script>
(function(){
var q=new URLSearchParams(location.search),run=q.get('run')||'',n=q.get('n')||'0';
function timing(){
  var p=performance.timing||{},pe=performance.getEntriesByType('paint')||[];
  var f=0; for(var i=0;i<pe.length;i++){ if(pe[i].name==='first-contentful-paint'){f=pe[i].startTime;} }
  var ns=Math.round(performance.timeOrigin||p.navigationStart||0);
  return '&pn='+Math.round(performance.now())+'&ns='+ns+'&dcl='+Math.round(p.domContentLoadedEventEnd||0)+
    '&ld='+Math.round(p.loadEventEnd||0)+'&fcp='+Math.round(f||0);
}
function send(ev){
  try{ (new Image()).src='/b?run='+encodeURIComponent(run)+'&ev='+ev+'&n='+n+timing(); }catch(e){}
}
addEventListener('load',function(){ send('ready'); });
addEventListener('visibilitychange',function(){ send(document.visibilityState==='visible'?'vis':'hid'); });
})();
</script></body></html>`;
}

function buildHeavy() {
  const cards = [];
  for (let i = 0; i < 900; i++) {
    cards.push(
      `<div class="card"><h3>Card ${i}</h3><p>${'Lorem ipsum dolor sit amet, consectetur adipiscing elit. '.repeat(6)}</p>` +
      `<img src="/px.png" width="24" height="24" alt=""><span class="badge">${i}</span></div>`
    );
  }
  return `<!doctype html><html><head><meta charset="utf-8"><title>heavy</title>
<style>
html,body{margin:0;background:#0d0d12;color:#cfcfd6;font:14px/1.45 sans-serif}
header{padding:18px;background:linear-gradient(135deg,#20203a,#3a2440)}
.wrap{display:grid;grid-template-columns:repeat(4,1fr);gap:10px;padding:12px}
.card{background:linear-gradient(#1b1b25,#131319);border-radius:8px;padding:10px;
box-shadow:0 3px 14px rgba(0,0,0,.55),inset 0 1px 0 rgba(255,255,255,.04)}
.card h3{margin:0 0 6px;font-size:14px;color:#9fd0ff}
.card p{margin:0;font-size:12px;color:#9a9aa8;filter:blur(0)}
.badge{display:inline-block;padding:2px 6px;border-radius:9px;background:#2b2b3d;font-size:11px}
table{border-collapse:collapse;margin:12px}td,th{border:1px solid #262636;padding:4px 8px;font-size:12px}
</style></head><body>
<header><h1>heavy page</h1><div id="stat">building</div></header>
<div class="wrap">${cards.join('')}</div>
<table><tbody id="tb"></tbody></table>
<script>
var tb=document.getElementById('tb'),rows=[];
for(var i=0;i<1500;i++){rows.push('<tr><td>'+i+'</td><td>lorem ipsum</td><td>'+(i*7%97)+'</td><td>'+(i*i%1000)+'</td></tr>');}
tb.innerHTML=rows.join('');
var q=new URLSearchParams(location.search),run=q.get('run')||'',n=q.get('n')||'0';
function timing(){
  var p=performance.timing||{},pe=performance.getEntriesByType('paint')||[];
  var f=0; for(var i=0;i<pe.length;i++){ if(pe[i].name==='first-contentful-paint'){f=pe[i].startTime;} }
  var ns=Math.round(performance.timeOrigin||p.navigationStart||0);
  return '&pn='+Math.round(performance.now())+'&ns='+ns+'&dcl='+Math.round(p.domContentLoadedEventEnd||0)+
    '&ld='+Math.round(p.loadEventEnd||0)+'&fcp='+Math.round(f||0);
}
function send(ev){ try{ (new Image()).src='/b?run='+encodeURIComponent(run)+'&ev='+ev+'&n='+n+timing(); }catch(e){} }
addEventListener('load',function(){ send('ready'); });
addEventListener('visibilitychange',function(){ send(document.visibilityState==='visible'?'vis':'hid'); });
</script></body></html>`;
}

const HEAVY = buildHeavy();
let server = null;

function startServer() {
  return new Promise((resolve, reject) => {
    server = http.createServer((req, res) => {
      const u = new URL(req.url, BASE);
      if (process.env.PERF_DEBUG) console.log(`[req ${Date.now()}] ${u.pathname}${u.search}`);
      if (u.pathname === '/b') {
        const b = {
          t: Date.now(),
          run: u.searchParams.get('run') || '',
          ev: u.searchParams.get('ev') || '',
          n: u.searchParams.get('n') || '',
          pn: Number(u.searchParams.get('pn') || 0),
          ns: Number(u.searchParams.get('ns') || 0),
          dcl: Number(u.searchParams.get('dcl') || 0),
          ld: Number(u.searchParams.get('ld') || 0),
          fcp: Number(u.searchParams.get('fcp') || 0),
        };
        beacons.push(b);
        for (let i = beaconWaiters.length - 1; i >= 0; i--) {
          const w = beaconWaiters[i];
          if (w.pred(b)) {
            beaconWaiters.splice(i, 1);
            clearTimeout(w.timer);
            w.resolve(b);
          }
        }
        res.writeHead(204, { 'Cache-Control': 'no-store' });
        res.end();
        return;
      }
      if (u.pathname === '/px.png') {
        res.writeHead(200, { 'Content-Type': 'image/png', 'Cache-Control': 'max-age=3600' });
        res.end(PNG_1PX);
        return;
      }
      if (u.pathname === '/heavy') {
        res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8', 'Cache-Control': 'no-store' });
        res.end(HEAVY);
        return;
      }
      if (u.pathname === '/probe' || u.pathname === '/') {
        res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8', 'Cache-Control': 'no-store' });
        res.end(probeHtml());
        return;
      }
      res.writeHead(204, { 'Cache-Control': 'no-store' });
      res.end();
    });
    server.on('error', reject);
    server.listen(PORT, '127.0.0.1', () => resolve());
  });
}

// ---------------------------------------------------------------- browsers

const PROFILES = path.join(WORK, 'profiles', BROWSER);

function profileDir(kind) { return path.join(PROFILES, kind); }

function prepareProfile(kind) {
  const dir = profileDir(kind);
  fs.mkdirSync(dir, { recursive: true });
  if (BROWSER === 'firefox') {
    // A killed run leaves a profile lock behind; only our own isolated profile is touched.
    for (const f of ['parent.lock', 'lock', '.startup-incomplete']) {
      try { fs.unlinkSync(path.join(dir, f)); } catch (e) {}
    }
    fs.writeFileSync(path.join(dir, 'user.js'), [
      'user_pref("browser.aboutwelcome.enabled", false);',
      'user_pref("browser.aboutwelcome.screens", "");',
      'user_pref("datareporting.policy.dataSubmissionEnabled", false);',
      'user_pref("datareporting.policy.dataSubmissionPolicyBypassNotification", true);',
      'user_pref("toolkit.telemetry.reportingpolicy.firstRun", false);',
      'user_pref("browser.ctrlTab.sortByRecentlyUsed", false);',
      'user_pref("browser.shell.checkDefaultBrowser", false);',
      'user_pref("browser.sessionstore.resume_from_crash", false);',
      'user_pref("browser.startup.homepage_override.mstone", "ignore");',
      'user_pref("browser.startup.page", 0);',
      '',
    ].join('\n'));
  }
  return dir;
}

function launchArgs(dir, url) {
  if (BROWSER === 'orvyn') return ['--profile', 'perf-' + BROWSER, url];
  if (BROWSER === 'chrome') {
    return [
      '--user-data-dir=' + dir,
      '--no-first-run',
      '--no-default-browser-check',
      '--disable-sync',
      '--window-size=' + WIN_W + ',' + WIN_H,
      url,
    ];
  }
  return ['-profile', dir, '-no-remote', '-wait-for-browser', '-url', url];
}

function launch(dir, url) {
  const env = Object.assign({}, process.env);
  if (BROWSER === 'orvyn') {
    env.ORVYN_DATA_DIR = path.join(dir, 'data');
    env.APPDATA = path.join(dir, 'appdata');
    env.LOCALAPPDATA = path.join(dir, 'localappdata');
    delete env.ORVYN_CDP_PORT;
    delete env.ORBIT_CDP_PORT;
    fs.mkdirSync(env.APPDATA, { recursive: true });
    fs.mkdirSync(env.LOCALAPPDATA, { recursive: true });
  }
  const t = Date.now();
  const p = spawn(EXE[BROWSER], launchArgs(dir, url), {
    env,
    stdio: 'ignore',
    windowsHide: false,
    detached: false,
  });
  p.on('error', () => {});
  return { p, t };
}

function alive(pid) {
  if (!pid) return false;
  const r = helper(['alive', String(pid)], 5000);
  return !!r.alive;
}

async function waitExit(p, ms) {
  const t0 = Date.now();
  let i = 0;
  while (Date.now() - t0 < ms) {
    if (p.exitCode !== null || p.signalCode) return true;
    if (i++ % 10 === 0 && !alive(p.pid)) return true;
    await sleep(50);
  }
  return false;
}

async function shutdown(inst) {
  const p = inst.p;
  const before = helper(['tree', String(p.pid), PROC_FILTER[BROWSER]], 15000);
  helper(['close', String(p.pid)], 5000);
  const ok = await waitExit(p, 9000);
  if (!ok && p.pid) spawnSync('taskkill', ['/PID', String(p.pid), '/T', '/F'], { stdio: 'ignore' });
  // leftover engine processes that outlived the launcher
  if (before && before.procs) {
    for (const pr of before.procs) {
      if (pr.pid === p.pid) continue;
      const a = helper(['alive', String(pr.pid)], 4000);
      if (a.alive) spawnSync('taskkill', ['/PID', String(pr.pid), '/F'], { stdio: 'ignore' });
    }
  }
  await sleep(120);
}

// ---------------------------------------------------------------- metrics

function treeStats() {
  const hwndInfo = helper(['window', String(currentPid)], 8000);
  if (!hwndInfo || !hwndInfo.ok) return null;
  const r = helper(['tree', String(currentPid), PROC_FILTER[BROWSER]], 20000);
  return r && r.procs ? r : null;
}

let currentPid = 0;

async function sampleIdle(seconds) {
  const a = treeStats();
  await sleep(seconds * 1000);
  const b = treeStats();
  if (!a || !b) return null;
  const cpu0 = a.cpuMs, cpu1 = b.cpuMs;
  const cpuPct = ((cpu1 - cpu0) / (seconds * 1000 * CORES)) * 100;
  return {
    wsMB: round(b.ws / 1048576),
    privMB: round(b.priv / 1048576),
    handles: b.handles,
    procs: b.count,
    cpuPct: round(Math.max(0, cpuPct), 2),
  };
}

// ---------------------------------------------------------------- browser driving

async function focusWindow(pid) {
  const r = await helperAsync(['focus', String(pid)], 8000);
  return !!(r && r.ok);
}

// Focus can be stolen by other windows (the chat window in this environment).
// Wait until two consecutive checks report our window as foreground.
async function ensureFocus(pid) {
  for (let i = 0; i < 12; i++) {
    const r = await helperAsync(['focus', String(pid)], 8000);
    if (r && r.ok) {
      await sleep(140);
      const f = await helperAsync(['fg'], 5000);
      if (f && f.pid === pid) return true;
    }
    await sleep(180);
  }
  return false;
}

async function typeUrl(url) {
  if (!(await ensureFocus(currentPid))) return { ok: false, err: 'nofocus' };
  const a = await helperAsync(['keys', String(currentPid), 'ctrl+l'], 15000);
  await sleep(160);
  const b = await helperAsync(['keys', String(currentPid), 'text:' + url], 20000);
  await sleep(90);
  const c = await helperAsync(['keys', String(currentPid), 'enter'], 15000);
  const ok = !!(a && a.ok && b && b.ok && c && c.ok);
  return { ok, t: c && c.t ? c.t : Date.now(), fg: c ? c.fg : false };
}

async function openTabWith(n, runId) {
  const url = `${BASE}/probe?run=${runId}&n=${n}`;
  if (!(await ensureFocus(currentPid))) return { ok: false, err: 'nofocus' };
  const tTab = await helperAsync(['keys', String(currentPid), 'ctrl+t'], 15000);
  const tStartTab = tTab && tTab.t ? tTab.t : Date.now();
  await sleep(180);
  const typed = await typeUrl(url);
  if (!typed || !typed.ok) return { ok: false, err: 'type' };
  const tEnter = typed.t || Date.now();
  const b = await onBeacon(x => x.run === runId && x.n === String(n) && x.ev === 'ready', 30000);
  return { ok: true, tStartTab, tEnter, b, navMs: b.t - tEnter, totalMs: b.t - tStartTab };
}

async function switchTo(expectedN, runId, back) {
  if (!(await ensureFocus(currentPid))) throw new Error('nofocus');
  const since = Date.now();
  const tKey = await helperAsync(['keys', String(currentPid), back ? 'ctrl+shift+tab' : 'ctrl+tab'], 15000);
  const sent = tKey && tKey.t ? tKey.t : Date.now();
  const b = await onBeacon(x => x.run === runId && x.ev === 'vis' && x.n === String(expectedN) && x.t >= since, 8000);
  return { ms: b.t - sent, n: b.n };
}

// ---------------------------------------------------------------- scenarios

function uid() { return Date.now().toString(36) + Math.floor(Math.random() * 1e6).toString(36); }

async function startupRun(cold) {
  const kind = cold ? 'cold' : 'warm';
  const dir = profileDir(kind);
  if (cold) { rmrf(dir); }
  prepareProfile(kind);
  const runId = uid();
  const url = `${BASE}/probe?run=${runId}&n=0`;
  const inst = launch(dir, url);
  currentPid = inst.p.pid;
  const b = await onBeacon(x => x.run === runId && x.ev === 'ready', 90000);
  const ms = b.t - inst.t;
  const dclMs = b.dcl && b.ns ? b.dcl - b.ns : null;
  await shutdown(inst);
  return { ms, dclMs, pn: b.pn || null };
}

async function interactionRun(idx) {
  const dir = profileDir('warm');
  prepareProfile('warm');
  const runId = uid();
  const inst = launch(dir, `${BASE}/probe?run=${runId}&n=0`);
  currentPid = inst.p.pid;
  const out = { run: idx, ok: false };

  try {
    await onBeacon(x => x.run === runId && x.ev === 'ready', 90000);
    helper(['waitwin', String(inst.p.pid)], 30000);
    helper(['resize', String(inst.p.pid), String(WIN_W), String(WIN_H)], 8000);
    helper(['topmost', String(inst.p.pid), 'on'], 5000);
    await sleep(400);
    if (!(await focusWindow(inst.p.pid))) throw new Error('no focus');
    await sleep(1200);

    // idle at 1 tab (memory right away, CPU over a window)
    out.idle1 = await sampleIdle(5);

    // new tab with a real page (tab 1)
    const nt = await openTabWith(1, runId);
    out.newTab = nt.ok ? { navMs: nt.navMs, totalMs: nt.totalMs } : null;
    await sleep(500);

    // switching with 2 tabs
    out.switch2 = await switchSeries(2, runId);

    // open up to 10 tabs
    for (let n = 2; n < 10; n++) await openTabWith(n, runId);
    await sleep(1600);
    out.idle10 = await sampleIdle(5);
    out.switch10 = await switchSeries(10, runId);

    // open up to 30 tabs
    for (let n = 10; n < 30; n++) await openTabWith(n, runId);
    await sleep(2000);
    out.switch30 = await switchSeries(30, runId);
    out.idle30 = await sampleIdle(5);

    // example.com: full address-bar cycle (Ctrl+L, type, Enter) -> first paint
    await ensureFocus(inst.p.pid);
    const tFlow = Date.now();
    await helperAsync(['keys', String(inst.p.pid), 'ctrl+l'], 15000);
    await sleep(200);
    await helperAsync(['keys', String(inst.p.pid), 'text:https://example.com'], 15000);
    await sleep(120);
    const ext = await helperAsync(['watchkeys', String(inst.p.pid), 'enter', '140', '320', '900', '380', '0.02', '12000', '40', '3'], 25000);
    if (process.env.PERF_DEBUG) console.log('  example raw', JSON.stringify(ext));
    out.example = ext && ext.ok && ext.delta >= 0 ? { enterMs: ext.delta, flowMs: ext.t + ext.delta - tFlow, frac: ext.frac, fg: ext.fg } : null;
    await sleep(1500);

    // heavy local page: beacon on window.load
    const heavyRun = runId + 'h';
    const heavyT = await typeUrl(`${BASE}/heavy?run=${heavyRun}&n=h`);
    if (heavyT && heavyT.ok) {
      const hb = await onBeacon(x => x.run === heavyRun && x.ev === 'ready', 30000);
      out.heavy = {
        ms: hb.t - heavyT.t,
        dclMs: hb.dcl && hb.ns ? hb.dcl - hb.ns : null,
        ldMs: hb.ld && hb.ns ? hb.ld - hb.ns : null,
      };
    }

    out.ok = true;
  } catch (e) {
    out.error = String(e && e.message || e);
  } finally {
    await shutdown(inst);
  }
  return out;
}

async function switchSeries(tabs, runId) {
  const dirs = [true, false, true, false, true, true];
  const res = [];
  let idx = tabs - 1; // currently on the last opened tab
  for (const back of dirs) {
    idx = back ? (idx - 1 + tabs) % tabs : (idx + 1) % tabs;
    try {
      const r = await switchTo(idx, runId, back);
      res.push(r.ms);
    } catch (e) { /* tab did not report visibility; skip sample */ }
    await sleep(220);
  }
  if (!res.length) return null;
  return { median: round(median(res)), worst: round(Math.max(...res)), n: res.length };
}

// ---------------------------------------------------------------- main

async function main() {
  fs.mkdirSync(path.join(WORK, 'results'), { recursive: true });
  fs.mkdirSync(PROFILES, { recursive: true });
  if (!fs.existsSync(EXE[BROWSER])) throw new Error('missing exe: ' + EXE[BROWSER]);
  if (!fs.existsSync(BIN)) throw new Error('missing helper: ' + BIN);

  await startServer();
  console.log(`[${BROWSER}] runs=${RUNS} stages=${STAGES} cores=${CORES}`);

  const result = {
    browser: BROWSER,
    started: new Date().toISOString(),
    cores: CORES,
    runs: RUNS,
    cold: [], warm: [], interaction: [],
  };

  if (STAGES.includes('startup')) {
    for (let i = 0; i < WARMUP; i++) {
      await startupRun(true).catch(e => console.log('warmup cold failed', e.message));
      await startupRun(false).catch(e => console.log('warmup warm failed', e.message));
    }
    for (let i = 0; i < RUNS; i++) {
      const r = await startupRun(true);
      result.cold.push(r);
      console.log(`  cold ${i + 1}/${RUNS}: ${r.ms} ms`);
    }
    for (let i = 0; i < RUNS; i++) {
      const r = await startupRun(false);
      result.warm.push(r);
      console.log(`  warm ${i + 1}/${RUNS}: ${r.ms} ms`);
    }
    // one warm profile is left behind for the interaction stage
  }

  if (STAGES.includes('tabs')) {
    if (WARMUP > 0) await interactionRun(-1).catch(e => console.log('warmup interaction failed', e.message));
    for (let i = 0; i < RUNS; i++) {
      let r = await interactionRun(i);
      if (!r.ok) {
        console.log(`  interaction ${i + 1}/${RUNS} retry after: ${r.error || 'unknown'}`);
        await sleep(1500);
        r = await interactionRun(i);
      }
      result.interaction.push(r);
      console.log(`  interaction ${i + 1}/${RUNS}: ${r.ok ? 'ok' : 'FAILED ' + r.error}`);
    }
  }

  result.finished = new Date().toISOString();
  const outFile = path.join(WORK, 'results', BROWSER + '.json');
  fs.writeFileSync(outFile, JSON.stringify(result, null, 2));
  console.log('saved ' + outFile);
  server.close();
}

main().catch(e => { console.error('FATAL', e); if (server) server.close(); process.exit(1); });
