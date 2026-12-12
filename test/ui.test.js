import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import vm from 'node:vm';

const ROOT = dirname(dirname(fileURLToPath(import.meta.url)));

function loadUiSandbox({ tauri = false, onInvoke = null } = {}) {
  const html = readFileSync(join(ROOT, 'ui', 'index.html'), 'utf8');
  const script = html.match(/<script>([\s\S]*?)<\/script>/)[1];

  const elements = new Map();
  const makeEl = (id) => ({
    id,
    hidden: false,
    disabled: false,
    value: '',
    textContent: '',
    innerHTML: '',
    className: '',
    maxLength: 0,
    checked: false,
    dataset: {},
    style: {},
    children: [],
    classList: {
      classes: new Set(),
      add(c) { this.classes.add(c); },
      toggle(c, on) { if (on) this.classes.add(c); else this.classes.delete(c); },
    },
    setAttribute() {},
    getAttribute() { return ''; },
    replaceChildren(...nodes) { this.children = [...nodes]; },
    append(...nodes) { this.children.push(...nodes); },
    querySelector() { return makeEl(`${id}-child`); },
    addEventListener() {},
  });
  const getEl = (id) => {
    if (!elements.has(id)) elements.set(id, makeEl(id));
    return elements.get(id);
  };
  const progressEl = makeEl('progress-bar-container');

  let logsFetchCount = 0;
  const sandbox = {
    window: tauri
      ? {
          __TAURI__: {
            core: {
              async invoke(cmd, args) {
                if (onInvoke) {
                  const res = await onInvoke(cmd, args);
                  if (res !== undefined) return res;
                }
                if (cmd === 'get_status') return { credentials: true, loggedIn: true, login: { running: false, error: null }, job: null };
                if (cmd === 'get_logs') { logsFetchCount++; return { logs: [] }; }
                return {};
              },
            },
            event: { async listen() { return () => {}; } },
          },
        }
      : {},
    document: {
      documentElement: makeEl('html'),
      getElementById: getEl,
      querySelector(sel) {
        if (sel === 'meta[name=token]') return { content: 'tok' };
        if (sel === '.progress') return progressEl;
        return makeEl(sel);
      },
      querySelectorAll() { return []; },
      createElement: (tag) => makeEl(tag),
      addEventListener() {},
    },
    IntersectionObserver: class { observe() {} },
    fetch: async (path) => {
      if (path === '/api/status') return { ok: true, async json() { return { credentials: true, loggedIn: true, login: { running: false, error: null }, job: null }; } };
      if (path === '/api/logs') { logsFetchCount++; return { ok: true, async json() { return { logs: [] }; } }; }
      return { ok: true, async json() { return {}; } };
    },
    setInterval: () => 1,
    clearInterval: () => {},
    setTimeout: () => 1,
    clearTimeout: () => {},
    confirm: () => true,
    console,
  };
  sandbox.globalThis = sandbox;
  vm.runInNewContext(script, sandbox);
  return { sandbox, getEl, progressEl, getLogsFetchCount: () => logsFetchCount, resetLogsCount: () => { logsFetchCount = 0; } };
}

test('Node mode refreshes Riwayat logs on every finished job (even without job.id)', async () => {
  const { sandbox, getLogsFetchCount, resetLogsCount } = loadUiSandbox({ tauri: false });
  await new Promise((r) => setTimeout(r, 20));
  resetLogsCount();

  // First finished job in Node mode (lib/server.js jobs do not have `id`)
  sandbox.applyJobUpdate({ type: 'trash', total: 2, done: 2, status: 'done', error: null, logFile: 'trash-1.json' });
  await new Promise((r) => setTimeout(r, 10));
  assert.equal(getLogsFetchCount(), 1);

  // Second finished job in Node mode must ALSO refresh Riwayat
  sandbox.applyJobUpdate({ type: 'restore', total: 2, done: 2, status: 'done', error: null, logFile: 'trash-1.json' });
  await new Promise((r) => setTimeout(r, 10));
  assert.equal(getLogsFetchCount(), 2);
});

test('Tauri mode deduplicates Riwayat refreshes for the same job.id', async () => {
  const { sandbox, getLogsFetchCount, resetLogsCount } = loadUiSandbox({ tauri: true });
  await new Promise((r) => setTimeout(r, 20));
  resetLogsCount();

  sandbox.applyJobUpdate({ id: 7, type: 'trash', total: 2, done: 2, status: 'done', error: null, logFile: 'trash-1.json' });
  sandbox.applyJobUpdate({ id: 7, type: 'trash', total: 2, done: 2, status: 'done', error: null, logFile: 'trash-1.json' });
  await new Promise((r) => setTimeout(r, 10));
  assert.equal(getLogsFetchCount(), 1);

  sandbox.applyJobUpdate({ id: 8, type: 'restore', total: 2, done: 2, status: 'done', error: null, logFile: 'trash-1.json' });
  await new Promise((r) => setTimeout(r, 10));
  assert.equal(getLogsFetchCount(), 2);
});

test('trash confirmation button stays disabled when target count is 0', async () => {
  const { sandbox, getEl } = loadUiSandbox({ tauri: true });
  await new Promise((r) => setTimeout(r, 20));
  getEl('confirm').value = '0';
  sandbox.renderTyped();
  assert.equal(getEl('trashBtn').disabled, true);
});

test('syncPills shows exact cutoff date hint for older-than filter', async () => {
  const { sandbox, getEl } = loadUiSandbox({ tauri: true });
  getEl('age').value = '1';
  getEl('ageUnit').value = 'y';
  sandbox.syncPills();
  assert.match(getEl('ageHint').textContent, /^Email sebelum /);

  getEl('age').value = '';
  sandbox.syncPills();
  assert.equal(getEl('ageHint').textContent, 'Kosongkan kalau nggak perlu.');
});

test('running job enables loading animation classes and clears them on completion', async () => {
  const { sandbox, progressEl } = loadUiSandbox({ tauri: true });
  sandbox.applyJobUpdate({ id: 1, type: 'trash', total: 1000, done: 0, status: 'running', error: null, logFile: 'trash-1.json' });
  assert.equal(progressEl.classList.classes.has('indeterminate'), true);

  sandbox.applyJobUpdate({ id: 1, type: 'trash', total: 1000, done: 500, status: 'running', error: null, logFile: 'trash-1.json' });
  assert.equal(progressEl.classList.classes.has('indeterminate'), false);
  assert.equal(progressEl.classList.classes.has('running'), true);

  sandbox.applyJobUpdate({ id: 1, type: 'trash', total: 1000, done: 1000, status: 'done', error: null, logFile: 'trash-1.json' });
  assert.equal(progressEl.classList.classes.has('running'), false);
  assert.equal(progressEl.classList.classes.has('indeterminate'), false);
});

test('Hasil preview hides raw Gmail query syntax box from users', () => {
  const html = readFileSync(join(ROOT, 'ui', 'index.html'), 'utf8');
  assert.equal(html.includes('id="queryText"'), false);
  assert.equal(html.includes('<code class="q"'), false);
});

test('preview shows loading state immediately, ignores stale overlapping responses, and renders clean 0-email state', async () => {
  const pending = [];
  const { getEl } = loadUiSandbox({
    tauri: true,
    onInvoke(cmd, args) {
      if (cmd === 'preview_emails') {
        return new Promise((resolve) => pending.push({ args, resolve }));
      }
      return undefined;
    },
  });

  // Trigger first slow preview (older-than: 2y)
  getEl('age').value = '2';
  getEl('ageUnit').value = 'y';
  const p1 = getEl('filters').onsubmit({ preventDefault() {} });
  assert.equal(getEl('previewLoading').hidden, false);
  assert.equal(getEl('previewResult').hidden, true);
  assert.equal(getEl('previewEmpty').hidden, true);

  // Trigger second faster preview (older-than: 1y) before first completes
  getEl('age').value = '1';
  getEl('ageUnit').value = 'y';
  const p2 = getEl('filters').onsubmit({ preventDefault() {} });

  // Second request resolves first with 0 emails
  pending[1].resolve({ query: 'older_than:1y -is:starred -is:important', count: 0, sample: [] });
  await p2;
  assert.equal(getEl('previewLoading').hidden, true);
  assert.equal(getEl('previewResult').hidden, true);
  assert.equal(getEl('previewEmpty').hidden, false);
  assert.equal(getEl('count').textContent, '0');
  assert.equal(getEl('legend').children.length, 1);

  // First stale request resolves later with 99 emails -> MUST be ignored
  pending[0].resolve({
    query: 'older_than:2y -is:starred -is:important',
    count: 99,
    sample: [{ date: '2023-01-01', from: 'Stale <stale@example.com>', subject: 'Old' }],
  });
  await p1;
  assert.equal(getEl('count').textContent, '0');
  assert.equal(getEl('previewResult').hidden, true);
});

test('all three quick recipes in HTML parse cleanly and send expected filters', () => {
  const html = readFileSync(join(ROOT, 'ui', 'index.html'), 'utf8');
  const recipes = [...html.matchAll(/data-recipe='([^']+)'/g)].map((m) => JSON.parse(m[1]));
  assert.deepEqual(recipes, [
    { 'older-than': '2y', category: 'promotions' },
    { 'older-than': '1y', category: 'social' },
    { 'older-than': '1y', query: 'larger:10M' },
  ]);
});

test('Finexy Bento UI contains zero inline style attributes (strict Tauri CSP safe)', () => {
  const html = readFileSync(join(ROOT, 'ui', 'index.html'), 'utf8');
  assert.equal(/\bstyle\s*=/i.test(html), false);
});

test('Finexy Bento UI switches light/dark theme, renders sender bars, filters preview table live, and sums Riwayat', async () => {
  const { sandbox, getEl } = loadUiSandbox({
    tauri: true,
    onInvoke(cmd) {
      if (cmd === 'get_logs') {
        return {
          logs: [
            { file: 'trash-2026-12-12T08-00-00Z.json', query: 'q1', count: 1200 },
            { file: 'trash-2026-12-11T08-00-00Z.json', query: 'q2', count: 300 },
          ],
        };
      }
      if (cmd === 'preview_emails') {
        return {
          query: 'older_than:2y -is:starred -is:important',
          count: 3,
          sample: [
            { id: '1', date: '2023-05-01', from: 'Toko Online <promo@toko.id>', subject: 'Diskon 50%' },
            { id: '2', date: '2023-04-10', from: 'Toko Online <promo@toko.id>', subject: 'Voucher Gratis' },
            { id: '3', date: '2023-03-15', from: 'Sosmed <notif@sosmed.com>', subject: 'Pesan baru masuk' },
          ],
        };
      }
      return undefined;
    },
  });

  await new Promise((r) => setTimeout(r, 20));
  assert.equal(getEl('statHistory').textContent, (1500).toLocaleString('id-ID'));

  sandbox.setTheme('dark');
  assert.equal(sandbox.document.documentElement.dataset.theme, 'dark');
  sandbox.setTheme('light');
  assert.equal(sandbox.document.documentElement.dataset.theme, 'light');

  getEl('age').value = '2';
  getEl('ageUnit').value = 'y';
  await getEl('filters').onsubmit({ preventDefault() {} });

  assert.equal(getEl('senderBars').children.length >= 2, true);
  assert.equal(getEl('sample').children.length, 3);

  getEl('previewSearch').value = 'sosmed';
  sandbox.filterPreviewTable();
  assert.equal(getEl('sample').children.length, 1);

  getEl('previewSearch').value = '';
  sandbox.filterPreviewTable();
  assert.equal(getEl('sample').children.length, 3);

  // Mobile theme toggle button flips theme cleanly
  getEl('mobileThemeBtn').onclick();
  assert.equal(sandbox.document.documentElement.dataset.theme, 'dark');
  getEl('mobileThemeBtn').onclick();
  assert.equal(sandbox.document.documentElement.dataset.theme, 'light');
});

test('responsive breakpoints cover desktop, tablet, and mobile without fixed 1560px cap or clipping overflow', () => {
  const html = readFileSync(join(ROOT, 'ui', 'index.html'), 'utf8');
  assert.equal(html.includes('max-width: 1560px'), false);
  assert.equal(html.includes('overflow: hidden; }\n    #previewPanel'), false);
  assert.equal(html.includes('@media (max-width: 1180px)'), true);
  assert.equal(html.includes('@media (max-width: 820px)'), true);
  assert.equal(html.includes('@media (max-width: 680px)'), true);
  assert.equal(html.includes('@media (max-width: 640px)'), true);
});
