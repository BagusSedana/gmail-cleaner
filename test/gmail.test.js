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

test('batchTrash & batchUntrash pakai /messages/batchModify dengan 204 kosong', async () => {
  const { fn, calls } = fakeFetch(() => ({ status: 204, body: '' }));
  const g = createGmail(token, fn);
  await g.trashBatch(['m1', 'm2']);
  await g.untrashBatch(['m1', 'm2']);
  assert.equal(calls.length, 2);
  assert.equal(calls[0].url.pathname, '/gmail/v1/users/me/messages/batchModify');
  assert.deepEqual(JSON.parse(calls[0].init.body), { ids: ['m1', 'm2'], addLabelIds: ['TRASH'] });
  assert.equal(calls[1].url.pathname, '/gmail/v1/users/me/messages/batchModify');
  assert.deepEqual(JSON.parse(calls[1].init.body), { ids: ['m1', 'm2'], removeLabelIds: ['TRASH'] });
});

test('error 403 Quota exceeded diulang sampai sukses', async () => {
  const { fn, calls } = fakeFetch((_u, _i, n) =>
    n === 1
      ? { status: 403, body: { error: { code: 403, message: "Quota exceeded for quota metric 'Total Query Cost'" } } }
      : { status: 204, body: '' },
  );
  await createGmail(token, fn, { baseBackoffMs: 5 }).trashBatch(['m1']);
  assert.equal(calls.length, 2);
});

test('tolak ID email tidak valid dan sensor project_number di error Gmail API', async () => {
  const { fn, calls } = fakeFetch(() => ({
    status: 403,
    body: { error: { code: 403, message: "Denied for consumer 'project_number:999888777'." } },
  }));
  const g = createGmail(token, fn);
  await assert.rejects(g.trash('../other'), /tidak valid/i);
  await assert.rejects(g.trashBatch(['ok1', 'bad/id']), /tidak valid/i);
  assert.equal(calls.length, 0);

  await assert.rejects(g.trash('abc123'), (err) => {
    assert.match(err.message, /project_number:\[REDACTED\]/);
    assert.equal(err.message.includes('999888777'), false);
    return true;
  });
});

test('listIds berhenti jika nextPageToken berulang (anti infinite loop)', async () => {
  const { fn } = fakeFetch(() => ({
    body: { messages: [{ id: 'a1' }], nextPageToken: 'stuck-token' },
  }));
  await assert.rejects(createGmail(token, fn).listIds('older_than:1y'), /berulang/i);
});
