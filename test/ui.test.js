import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import vm from 'node:vm';

const ROOT = dirname(dirname(fileURLToPath(import.meta.url)));

function loadUiSandbox({ tauri = false } = {}) {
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
    classList: {
      classes: new Set(),
      add(c) { this.classes.add(c); },
      toggle(c, on) { if (on) this.classes.add(c); else this.classes.delete(c); },
    },
    setAttribute() {},
    getAttribute() { return ''; },
    replaceChildren() {},
    append() {},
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
              async invoke(cmd) {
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
