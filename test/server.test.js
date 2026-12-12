import { test, before, after } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, readdir, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createApp, listen } from '../lib/server.js';

const TOKEN = 'rahasia-tes';
let server, base, logDir, gmail;

function fakeGmail(ids) {
  const trashed = [], untrashed = [];
  return {
    trashed, untrashed, lastQuery: null,
    async listIds(q) { this.lastQuery = q; return ids; },
    async getMeta(id) { return { id, from: `<b>${id}</b>@x.com`, subject: 's', date: '2020-01-01' }; },
    async trash(id) { trashed.push(id); },
    async untrash(id) { untrashed.push(id); },
  };
}

before(async () => {
  logDir = await mkdtemp(join(tmpdir(), 'gc-'));
  gmail = fakeGmail(['a', 'b', 'c']);
  const handler = createApp({
    html: '<meta content="__TOKEN__">', token: TOKEN, logDir,
    getGmail: async () => gmail,
    login: async () => {},
    status: async () => ({ credentials: true, loggedIn: true }),
  });
  server = await listen(handler, 0);
  base = `http://127.0.0.1:${server.address().port}`;
});
after(async () => { server.close(); await rm(logDir, { recursive: true, force: true }); });

const post = (path, body, token = TOKEN) => fetch(base + path, {
  method: 'POST', headers: { 'x-token': token, 'Content-Type': 'application/json' }, body: JSON.stringify(body),
});
const waitJob = async () => {
  for (let i = 0; i < 50; i++) {
    const { job } = await (await fetch(base + '/api/status', { headers: { 'x-token': TOKEN } })).json();
    if (job && job.status !== 'running') return job;
    await new Promise((r) => setTimeout(r, 10));
  }
  throw new Error('job nggak selesai');
};

test('halaman utama nyisipin token', async () => {
  assert.equal(await (await fetch(base + '/')).text(), `<meta content="${TOKEN}">`);
});

test('API ditolak tanpa token yang benar', async () => {
  const res = await post('/api/preview', { filters: { 'older-than': '5y' } }, 'salah');
  assert.equal(res.status, 403);
});

test('API ditolak kalau Host bukan localhost (DNS rebinding)', async () => {
  const { request } = await import('node:http');
  const status = await new Promise((resolve) => {
    request(base + '/', { headers: { host: 'evil.example' } }, (res) => resolve(res.statusCode)).end();
  });
  assert.equal(status, 403);
});

test('preview balikin jumlah, query dengan proteksi, dan contoh', async () => {
  const r = await (await post('/api/preview', { filters: { 'older-than': '5y', evil: 'x' }, show: 2 })).json();
  assert.equal(r.count, 3);
  assert.equal(r.sample.length, 2);
  assert.match(r.query, /older_than:5y -is:starred -is:important$/);
});

test('preview tanpa filter ditolak', async () => {
  const res = await post('/api/preview', { filters: {} });
  assert.equal(res.status, 400);
});

test('trash ditolak kalau angka konfirmasi salah, tanpa buang apa pun', async () => {
  const res = await post('/api/trash', { filters: { 'older-than': '5y' }, confirm: '99' });
  assert.equal(res.status, 409);
  assert.equal((await res.json()).count, 3);
  assert.equal(gmail.trashed.length, 0);
});

test('trash dengan limit + konfirmasi benar: buang, simpan log, lalu restore', async () => {
  const res = await post('/api/trash', { filters: { 'older-than': '5y' }, limit: 2, confirm: '2' });
  assert.equal(res.status, 200);
  const job = await waitJob();
  assert.equal(job.status, 'done');
  assert.deepEqual(gmail.trashed, ['a', 'b']);

  const [file] = await readdir(logDir);
  assert.deepEqual(JSON.parse(await readFile(join(logDir, file), 'utf8')).ids, ['a', 'b']);
  const { logs } = await (await fetch(base + '/api/logs', { headers: { 'x-token': TOKEN } })).json();
  assert.equal(logs[0].count, 2);

  assert.equal((await post('/api/restore', { file })).status, 200);
  await waitJob();
  assert.deepEqual(gmail.untrashed, ['a', 'b']);
});

test('restore nolak nama file aneh (path traversal)', async () => {
  const res = await post('/api/restore', { file: '../token.json' });
  assert.equal(res.status, 400);
});

test('server pasang header keamanan dan tolak Origin lintas-situs', async () => {
  const home = await fetch(base + '/');
  assert.equal(home.headers.get('x-frame-options'), 'DENY');
  assert.equal(home.headers.get('referrer-policy'), 'no-referrer');
  assert.match(home.headers.get('content-security-policy'), /frame-ancestors 'none'/);

  const cross = await fetch(base + '/api/status', {
    headers: { 'x-token': TOKEN, origin: 'https://evil.example' },
  });
  assert.equal(cross.status, 403);
});

test('restore nolak file log yang berisi ID email tidak valid', async () => {
  const { writeFile } = await import('node:fs/promises');
  await writeFile(join(logDir, 'trash-bad-ids.json'), JSON.stringify({ query: 'q', ids: ['../settings'] }));
  const res = await post('/api/restore', { file: 'trash-bad-ids.json' });
  assert.equal(res.status, 400);
});

test('server rate limiter blokir spam action dan percobaan token salah dengan 429', async () => {
  const limited = await listen(
    createApp({
      html: '<meta content="__TOKEN__">',
      token: TOKEN,
      logDir,
      getGmail: async () => gmail,
      login: async () => {},
      status: async () => ({ credentials: true, loggedIn: true }),
      rateLimit: { windowMs: 60_000, readMax: 10, actionMax: 2, authFailMax: 2 },
    }),
    0,
  );
  const url = `http://127.0.0.1:${limited.address().port}`;
  try {
    const reqAction = () =>
      fetch(url + '/api/preview', {
        method: 'POST',
        headers: { 'x-token': TOKEN, 'Content-Type': 'application/json' },
        body: JSON.stringify({ filters: { 'older-than': '5y' } }),
      });
    assert.equal((await reqAction()).status, 200);
    assert.equal((await reqAction()).status, 200);
    const blocked = await reqAction();
    assert.equal(blocked.status, 429);
    assert.ok(Number(blocked.headers.get('retry-after')) >= 1);

    const badTok = () => fetch(url + '/api/status', { headers: { 'x-token': 'wrong' } });
    assert.equal((await badTok()).status, 403);
    assert.equal((await badTok()).status, 403);
    assert.equal((await badTok()).status, 429);
  } finally {
    limited.close();
  }
});
