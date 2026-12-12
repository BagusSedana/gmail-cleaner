#!/usr/bin/env node
// gmail-cleaner: preview → konfirmasi → buang ke Trash. Lihat README.md.
import { parseArgs } from 'node:util';
import { readFile, writeFile, mkdir, access } from 'node:fs/promises';
import { createInterface } from 'node:readline/promises';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { randomBytes } from 'node:crypto';
import { buildQuery } from './lib/query.js';
import { BATCH_SIZE, createGmail, isValidMessageId, mapLimit } from './lib/gmail.js';
import { loadClient, login, tokenProvider, openBrowser } from './lib/auth.js';
import { createApp, listen } from './lib/server.js';

const ROOT = dirname(fileURLToPath(import.meta.url));
const CREDENTIALS = join(ROOT, 'credentials.json');
const TOKEN = join(ROOT, 'token.json');
const LOG_DIR = join(ROOT, 'logs');
const CONCURRENCY = 5;

const HELP = `
Pakai:
  node cli.js ui                       Buka tampilan web di browser (paling gampang)
  node cli.js login                    Login akun Google (sekali aja)
  node cli.js preview [filter...]      Lihat berapa & email apa aja yang kena (nggak ngapa-ngapain)
  node cli.js trash   [filter...]      Buang ke Trash (minta konfirmasi dulu)
  node cli.js restore logs/<file>.json Balikin email dari Trash pakai file log

Filter (boleh digabung, semuanya harus cocok):
  --older-than 3y          Lebih tua dari 3 tahun (bisa 6m = 6 bulan, 90d = 90 hari)
  --before 2022-01-01      Sebelum tanggal ini
  --category promotions    promotions, social, updates, forums (pisah koma)
  --from a@x.com,toko.com  Pengirim tertentu (pisah koma)
  --query "has:attachment" Query Gmail bebas

Opsi lain:
  --show 20                Jumlah contoh email yang ditampilkan (default 20)
  --limit 100              trash: cuma buang N email terbaru dulu (buat coba-coba)
  --port 3737              ui: port tampilan web (default 3737)

Email berbintang & bertanda "Penting" SELALU dilindungi.
`;

const progress = (label) => (n) => process.stdout.write(`\r${label} ${n}...`);

async function gmailClient() {
  const client = await loadClient(CREDENTIALS);
  return createGmail(await tokenProvider(client, TOKEN));
}

function positiveInt(v, name, fallback) {
  if (v === undefined) return fallback;
  const n = Number(v);
  if (!Number.isInteger(n) || n < 1) throw new Error(`--${name} harus angka bulat > 0 (dapat: "${v}")`);
  return n;
}

async function find(gmail, q) {
  console.log(`Query Gmail: ${q}\n`);
  const ids = await gmail.listIds(q, progress('Menghitung email'));
  process.stdout.write('\r' + ' '.repeat(40) + '\r');
  return ids;
}

async function showSample(gmail, ids, n) {
  const sample = await mapLimit(ids.slice(0, n), CONCURRENCY, (id) => gmail.getMeta(id));
  for (const m of sample) {
    const date = new Date(m.date);
    const d = isNaN(date) ? m.date : date.toISOString().slice(0, 10);
    console.log(`  ${d}  ${m.from.slice(0, 40).padEnd(40)}  ${m.subject.slice(0, 60)}`);
  }
  if (ids.length > n) console.log(`  ... dan ${ids.length - n} email lainnya (tambah --show buat lihat lebih banyak)`);
}

async function cmdPreview(values) {
  const q = buildQuery(values);
  const show = positiveInt(values.show, 'show', 20);
  const gmail = await gmailClient();
  const ids = await find(gmail, q);
  console.log(`📬 ${ids.length} email cocok.\n`);
  if (ids.length) await showSample(gmail, ids, show);
  console.log('\nIni cuma preview, belum ada yang dihapus.');
}

async function cmdTrash(values) {
  const q = buildQuery(values);
  const show = positiveInt(values.show, 'show', 20);
  const limit = positiveInt(values.limit, 'limit', Infinity);
  const gmail = await gmailClient();
  const all = await find(gmail, q);
  const ids = all.slice(0, limit);
  if (ids.length === 0) return console.log('Nggak ada email yang cocok. Selesai.');

  console.log(`🗑️  ${ids.length} email bakal dibuang ke Trash${ids.length < all.length ? ` (dari ${all.length} yang cocok)` : ''}. Contohnya:\n`);
  await showSample(gmail, ids, show);

  const rl = createInterface({ input: process.stdin, output: process.stdout });
  const answer = await rl.question(`\nKetik angka ${ids.length} buat lanjut (apa pun selain itu = batal): `);
  rl.close();
  if (answer.trim() !== String(ids.length)) return console.log('Dibatalkan. Nggak ada yang dihapus.');

  // Simpan daftar ID dulu, biar bisa di-restore kalau nyesel.
  await mkdir(LOG_DIR, { recursive: true });
  const logFile = join(LOG_DIR, `trash-${new Date().toISOString().replace(/[:.]/g, '-')}.json`);
  await writeFile(logFile, JSON.stringify({ query: q, ids }, null, 2), { mode: 0o600 });

  let done = 0;
  for (let i = 0; i < ids.length; i += BATCH_SIZE) {
    const chunk = ids.slice(i, i + BATCH_SIZE);
    await gmail.trashBatch(chunk);
    done += chunk.length;
    progress('Membuang ke Trash')(done);
  }
  console.log(`\n✅ ${done} email masuk Trash. Gmail otomatis hapus permanen setelah 30 hari.`);
  console.log(`Nyesel? Jalankan: node cli.js restore ${logFile}`);
}

async function cmdRestore(file) {
  if (!file) throw new Error('Kasih file log-nya, contoh: node cli.js restore logs/trash-....json');
  const parsed = JSON.parse(await readFile(file, 'utf8'));
  const ids = parsed?.ids;
  if (!Array.isArray(ids) || ids.length === 0 || !ids.every(isValidMessageId)) {
    throw new Error('Isi file log restore tidak valid.');
  }
  const gmail = await gmailClient();
  let done = 0;
  for (let i = 0; i < ids.length; i += BATCH_SIZE) {
    const chunk = ids.slice(i, i + BATCH_SIZE);
    await gmail.untrashBatch(chunk);
    done += chunk.length;
    progress('Mengembalikan')(done);
  }
  console.log(`\n✅ ${done} email dikembalikan dari Trash.`);
}

async function cmdUi(values) {
  const port = positiveInt(values.port, 'port', 3737);
  const exists = (p) => access(p).then(() => true, () => false);
  const handler = createApp({
    html: await readFile(join(ROOT, 'ui', 'index.html'), 'utf8'),
    token: randomBytes(24).toString('hex'),
    logDir: LOG_DIR,
    concurrency: CONCURRENCY,
    getGmail: gmailClient,
    login: async () => login(await loadClient(CREDENTIALS), TOKEN),
    status: async () => ({ credentials: await exists(CREDENTIALS), loggedIn: await exists(TOKEN) }),
  });
  await listen(handler, port);
  const url = `http://127.0.0.1:${port}`;
  console.log(`✨ Tampilan gmail-cleaner jalan di ${url}\n   Tekan Ctrl+C buat berhenti.`);
  openBrowser(url);
}

async function main() {
  const { values, positionals } = parseArgs({
    allowPositionals: true,
    options: {
      'older-than': { type: 'string' },
      before: { type: 'string' },
      category: { type: 'string' },
      from: { type: 'string' },
      query: { type: 'string' },
      show: { type: 'string' },
      limit: { type: 'string' },
      port: { type: 'string' },
      help: { type: 'boolean', short: 'h' },
    },
  });
  const [cmd, arg] = positionals;

  if (cmd === 'login') {
    await login(await loadClient(CREDENTIALS), TOKEN);
    return console.log('✅ Login berhasil. Coba: node cli.js preview --older-than 5y');
  }
  if (cmd === 'preview') return cmdPreview(values);
  if (cmd === 'trash') return cmdTrash(values);
  if (cmd === 'restore') return cmdRestore(arg);
  if (cmd === 'ui') return cmdUi(values);
  console.log(HELP);
}

main().catch((err) => {
  console.error(`\n❌ ${err.message}`);
  process.exit(1);
});
