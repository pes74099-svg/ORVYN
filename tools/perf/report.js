// Builds docs/PERF_COMPARE.md from D:\build\perf\results\*.json
// Usage: node tools/perf/report.js [--out docs/PERF_COMPARE.md]

const fs = require('fs');
const path = require('path');

const WORK = 'D:\\build\\perf';
const argv = process.argv.slice(2);
const outArg = (() => { const i = argv.indexOf('--out'); return i >= 0 ? argv[i + 1] : null; })();
const OUT = outArg || path.join('C:\\orbit', 'docs', 'PERF_COMPARE.md');

const ORDER = ['orvyn', 'chrome', 'firefox'];
const LABEL = { orvyn: 'ORVYN 1.2', chrome: 'Chrome 158', firefox: 'Firefox 161' };

function load(name) {
  const f = path.join(WORK, 'results', name + '.json');
  if (!fs.existsSync(f)) return null;
  try { return JSON.parse(fs.readFileSync(f, 'utf8')); } catch (e) { return null; }
}

function median(a) {
  if (!a || !a.length) return null;
  const s = a.slice().sort((x, y) => x - y);
  const m = s.length >> 1;
  return s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2;
}
function r(v, d) {
  if (v === null || v === undefined || !isFinite(v)) return null;
  const f = Math.pow(10, d === undefined ? 0 : d);
  return Math.round(v * f) / f;
}
function pick(list, fn) {
  return (list || []).map(fn).filter(v => v !== null && v !== undefined && isFinite(v));
}
function stat(values) {
  if (!values.length) return { med: null, worst: null, n: 0 };
  return { med: median(values), worst: Math.max.apply(null, values), n: values.length };
}
function cell(s, unit) {
  if (!s || s.med === null) return '—';
  return `${r(s.med, 1)}${unit || ''} / ${r(s.worst, 1)}${unit || ''}`;
}

const data = {};
for (const b of ORDER) data[b] = load(b);

const okRuns = b => ((data[b] && data[b].interaction) || []).filter(x => x.ok);
const allRuns = b => (data[b] && data[b].interaction) || [];

function metric(name, unit, getter, opts) {
  const o = opts || {};
  const s = {};
  for (const b of ORDER) s[b] = stat(pick(o.source === 'all' ? allRuns(b) : okRuns(b), getter));
  return { name, unit, s, higherBetter: !!o.higherBetter };
}

const M = [];
M.push(metric('Холодный старт → страница загружена', ' мс', () => null)); // replaced below
M.length = 0;

function metricCold(name) {
  const s = {};
  for (const b of ORDER) s[b] = stat(pick((data[b] && data[b].cold) || [], x => x.ms));
  return { name, unit: ' мс', s };
}
function metricWarm(name) {
  const s = {};
  for (const b of ORDER) s[b] = stat(pick((data[b] && data[b].warm) || [], x => x.ms));
  return { name, unit: ' мс', s };
}

const rows = [
  metricCold('Холодный старт (новый профиль) → load'),
  metricWarm('Тёплый старт (тот же профиль) → load'),
  metric('Новая вкладка: Enter → страница загружена', ' мс', x => (x.newTab ? x.newTab.navMs : null)),
  metric('Новая вкладка: Ctrl+T → страница загружена', ' мс', x => (x.newTab ? x.newTab.totalMs : null)),
  metric('Переключение при 2 вкладках', ' мс', x => (x.switch2 ? x.switch2.median : null)),
  metric('Переключение при 10 вкладках', ' мс', x => (x.switch10 ? x.switch10.median : null)),
  metric('Переключение при 30 вкладках', ' мс', x => (x.switch30 ? x.switch30.median : null)),
  metric('example.com: Enter → первая отрисовка', ' мс', x => (x.example ? x.example.enterMs : null)),
  metric('example.com: Ctrl+L → отрисовка (полный цикл)', ' мс', x => (x.example ? x.example.flowMs : null)),
  metric('Тяжёлая локальная страница: Enter → load', ' мс', x => (x.heavy ? x.heavy.ms : null)),
  metric('Тяжёлая страница: DOMContentLoaded (движок)', ' мс', x => (x.heavy ? x.heavy.dclMs : null)),
  metric('Память, 1 вкладка (working set)', ' МБ', x => (x.idle1 ? x.idle1.wsMB : null), { source: 'all' }),
  metric('Память, 10 вкладок (working set)', ' МБ', x => (x.idle10 ? x.idle10.wsMB : null), { source: 'all' }),
  metric('Память, 30 вкладок (working set)', ' МБ', x => (x.idle30 ? x.idle30.wsMB : null), { source: 'all' }),
  metric('Память, 30 вкладок (private bytes)', ' МБ', x => (x.idle30 ? x.idle30.privMB : null), { source: 'all' }),
  metric('CPU в покое, 1 вкладка', ' %', x => (x.idle1 ? x.idle1.cpuPct : null), { source: 'all' }),
  metric('CPU в покое, 10 вкладок', ' %', x => (x.idle10 ? x.idle10.cpuPct : null), { source: 'all' }),
  metric('CPU в покое, 30 вкладок', ' %', x => (x.idle30 ? x.idle30.cpuPct : null), { source: 'all' }),
];

function gap(b) {
  const best = Math.min.apply(null, ORDER.map(x => (b.s[x].med === null ? Infinity : b.s[x].med)));
  const o = b.s.orvyn.med;
  if (o === null || !isFinite(best) || best === 0) return '—';
  const g = ((o - best) / best) * 100;
  return (g > 0 ? '+' : '') + r(g, 0) + '%';
}

const lines = [];
lines.push('# ORVYN 1.2 — сравнение производительности с Chrome и Firefox');
lines.push('');
lines.push(`Сгенерировано: ${new Date().toISOString()}`);
lines.push('');
lines.push('Методика: одинаковый локальный HTTP-сервер, изолированные профили, реальный ввод (SendInput),');
lines.push('одинаковые окна 1280×860. Каждая ячейка — «медиана / худший» по прогонам.');
lines.push('');
lines.push('| Метрика | ORVYN | Chrome | Firefox | Разрыв ORVYN к лучшему |');
lines.push('|---|---|---|---|---|');
for (const row of rows) {
  lines.push(`| ${row.name} | ${cell(row.s.orvyn, row.unit)} | ${cell(row.s.chrome, row.unit)} | ${cell(row.s.firefox, row.unit)} | ${gap(row)} |`);
}
lines.push('');
lines.push('## Служебное');
lines.push('');
for (const b of ORDER) {
  const d = data[b];
  if (!d) { lines.push(`- ${LABEL[b]}: нет данных`); continue; }
  const ok = okRuns(b).length;
  lines.push(`- ${LABEL[b]}: прогонов ${allRuns(b).length}, успешных ${ok}, холодных ${(d.cold || []).length}, тёплых ${(d.warm || []).length}, потоков ${d.cores}`);
}
lines.push('');
lines.push('## Ограничения');
lines.push('');
lines.push('- «Холодный старт» = удалённый профиль браузера; кеш ОС и бинарники уже в памяти, это не первый запуск после перезагрузки.');
lines.push('- Перезагрузка профиля у Chrome/ORVYN включает создание профиля WebView2/Chromium, у Firefox — first-run инициализацию.');
lines.push('- Переключение вкладок измеряется до события `visibilitychange` + beacon, без учёта отрисовки кадра.');
lines.push('- example.com — реальная сеть: в выборку попадает сетевая задержка, поэтому разброс выше, чем на локальных страницах.');
lines.push('- CPU в покое — доля от всех 12 потоков за окно 5 с.');

fs.mkdirSync(path.dirname(OUT), { recursive: true });
fs.writeFileSync(OUT, lines.join('\n') + '\n');
console.log('wrote ' + OUT);
for (const row of rows) {
  console.log([row.name, cell(row.s.orvyn, row.unit), cell(row.s.chrome, row.unit), cell(row.s.firefox, row.unit), gap(row)].join(' | '));
}
