import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createGmail, mapLimit } from '../lib/gmail.js';

function fakeFetch(handler) {
  const calls = [];
  const fn = async (url, init) => {
    calls.push({ url: new URL(url), init });
    const { status = 200, body = {} } = handler(new URL(url), init, calls.length);
    return { status, ok: status < 400, json: async () => body, text: async () => JSON.stringify(body) };
  };
  return { fn, calls };
}

const token = async () => 'TOKEN';

test('listIds ngikutin semua halaman', async () => {
  const { fn, calls } = fakeFetch((url) =>
    url.searchParams.get('pageToken')
      ? { body: { messages: [{ id: 'c' }] } }
      : { body: { messages: [{ id: 'a' }, { id: 'b' }], nextPageToken: 'p2' } },
  );
  const ids = await createGmail(token, fn).listIds('older_than:3y');
  assert.deepEqual(ids, ['a', 'b', 'c']);
  assert.equal(calls[0].url.searchParams.get('q'), 'older_than:3y');
  assert.equal(calls[0].init.headers.Authorization, 'Bearer TOKEN');
});

test('getMeta ambil From/Subject/Date', async () => {
  const { fn } = fakeFetch(() => ({
    body: { payload: { headers: [{ name: 'From', value: 'Toko <a@x.com>' }, { name: 'Subject', value: 'Promo' }] } },
  }));
  const m = await createGmail(token, fn).getMeta('id1');
  assert.deepEqual(m, { id: 'id1', from: 'Toko <a@x.com>', subject: 'Promo', date: '' });
});

test('trash pakai endpoint /trash (bukan delete permanen)', async () => {
  const { fn, calls } = fakeFetch(() => ({ body: {} }));
  await createGmail(token, fn).trash('id1');
  assert.equal(calls[0].url.pathname, '/gmail/v1/users/me/messages/id1/trash');
  assert.equal(calls[0].init.method, 'POST');
});

test('error 4xx dilempar, nggak diulang', async () => {
  const { fn, calls } = fakeFetch(() => ({ status: 403, body: { error: 'nope' } }));
  await assert.rejects(createGmail(token, fn).trash('x'), /403/);
  assert.equal(calls.length, 1);
});

test('mapLimit jaga jumlah paralel & urutan hasil', async () => {
  let running = 0, max = 0;
  const out = await mapLimit([1, 2, 3, 4, 5, 6], 2, async (x) => {
    max = Math.max(max, ++running);
    await new Promise((r) => setTimeout(r, 5));
    running--;
    return x * 10;
  });
  assert.deepEqual(out, [10, 20, 30, 40, 50, 60]);
  assert.equal(max, 2);
});
