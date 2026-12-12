import { test } from 'node:test';
import assert from 'node:assert/strict';
import { buildQuery, PROTECT } from '../lib/query.js';

test('gabung semua filter + selalu lindungi email penting/berbintang', () => {
  const q = buildQuery({
    'older-than': '3y',
    before: '2022-01-01',
    category: 'promotions,social',
    from: 'a@x.com, toko.com',
    query: 'has:attachment',
  });
  assert.equal(
    q,
    `older_than:3y before:2022/01/01 (category:promotions OR category:social) (from:a@x.com OR from:toko.com) (has:attachment) ${PROTECT}`,
  );
});

test('satu nilai nggak pakai kurung', () => {
  assert.equal(buildQuery({ category: 'Promotions' }), `category:promotions ${PROTECT}`);
});

test('proteksi tetap nempel walau pakai query bebas', () => {
  assert.ok(buildQuery({ query: 'is:starred' }).endsWith('-is:starred -is:important'));
});

test('tanpa filter ditolak (biar nggak kena semua email)', () => {
  assert.throws(() => buildQuery({}), /minimal satu filter/);
  assert.throws(() => buildQuery({ from: ' , ' }), /minimal satu filter/);
});

test('input aneh ditolak', () => {
  assert.throws(() => buildQuery({ 'older-than': '3 tahun' }), /older-than/);
  assert.throws(() => buildQuery({ before: '01-01-2022' }), /before/);
  assert.throws(() => buildQuery({ category: 'spam' }), /Kategori/);
});
