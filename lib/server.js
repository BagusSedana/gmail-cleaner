// Server lokal buat tampilan web (node cli.js ui). Cuma bisa diakses dari komputer ini.
import { createServer } from 'node:http';
import { readFile, writeFile, mkdir, readdir, lstat } from 'node:fs/promises';
import { join } from 'node:path';
import { timingSafeEqual } from 'node:crypto';
import { buildQuery } from './query.js';
import { BATCH_SIZE, isValidMessageId, mapLimit } from './gmail.js';

const FILTER_KEYS = ['older-than', 'before', 'category', 'from', 'query'];
const LOG_NAME = /^trash-[\w-]+\.json$/;
const MAX_LOG_FILE_BYTES = 32 * 1024 * 1024;
const MAX_CONCURRENT_PREVIEWS = 2;
const CSP = "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'";

function createRateLimiter(maxHits, windowMs) {
  const hits = [];
  return () => {
    const now = Date.now();
    while (hits.length && now - hits[0] >= windowMs) hits.shift();
    if (hits.length >= maxHits) return false;
    hits.push(now);
    return true;
  };
}

function tokenMatches(provided, expected) {
  const a = Buffer.from(String(provided ?? ''), 'utf8');
  const b = Buffer.from(String(expected ?? ''), 'utf8');
  return a.length === b.length && timingSafeEqual(a, b);
}

async function readSafeLog(logDir, file) {
  const full = join(logDir, file);
  const st = await lstat(full);
  if (!st.isFile() || st.isSymbolicLink()) throw new HttpError(400, 'File log tidak valid.');
  if (st.size > MAX_LOG_FILE_BYTES) throw new HttpError(400, 'File log terlalu besar.');
  const parsed = JSON.parse(await readFile(full, 'utf8'));
  if (!Array.isArray(parsed?.ids) || !parsed.ids.every(isValidMessageId)) {
    throw new HttpError(400, 'Isi file log tidak valid.');
  }
  return parsed;
}

class HttpError extends Error {
  constructor(status, message, extra = {}) {
    super(message);
    this.status = status;
    this.extra = extra;
  }
}

function pickFilters(raw = {}) {
  const out = {};
  for (const k of FILTER_KEYS) {
    const v = typeof raw[k] === 'string' ? raw[k].trim() : '';
    if (v) out[k] = v;
  }
  return out;
}

async function readJson(req) {
  let size = 0;
  const chunks = [];
  for await (const c of req) {
    size += c.length;
    if (size > 100_000) throw new HttpError(413, 'Request kegedean.');
    chunks.push(c);
  }
  try {
    return chunks.length ? JSON.parse(Buffer.concat(chunks).toString('utf8')) : {};
  } catch {
    throw new HttpError(400, 'Body bukan JSON yang valid.');
  }
}

/**
 * opts: { html, token, logDir, getGmail, login, status, concurrency }
 * - getGmail(): Promise<gmail client>  (dibuat baru tiap dipakai, biar token terbaru kebaca)
 * - login(): Promise<void>             (buka browser login Google)
 * - status(): Promise<{ credentials: boolean, loggedIn: boolean }>
 */
export function createApp({ html, token, logDir, getGmail, login, status, concurrency = 5, rateLimit = {} }) {
  let job = null; // { type, total, done, status, error, logFile }
  let starting = false;
  let activePreviews = 0;
  let loginState = { running: false, error: null };
  const windowMs = rateLimit.windowMs ?? 60_000;
  const allowRead = createRateLimiter(rateLimit.readMax ?? 180, windowMs);
  const allowAction = createRateLimiter(rateLimit.actionMax ?? 20, windowMs);
  const allowAuthFail = createRateLimiter(rateLimit.authFailMax ?? 20, windowMs);

  function startJob(type, ids, fn, extra = {}, batchFn = null) {
    job = { type, total: ids.length, done: 0, status: 'running', error: null, ...extra };
    const current = job;
    const run = batchFn
      ? (async () => {
          for (let i = 0; i < ids.length; i += BATCH_SIZE) {
            const chunk = ids.slice(i, i + BATCH_SIZE);
            await batchFn(chunk);
            current.done += chunk.length;
          }
        })()
      : mapLimit(ids, concurrency, async (id) => {
          await fn(id);
          current.done++;
        });
    run
      .then(() => { current.status = 'done'; })
      .catch((err) => { current.status = 'error'; current.error = err.message; });
    return job;
  }

  function ensureIdle() {
    if (starting || job?.status === 'running') throw new HttpError(409, 'Masih ada proses yang jalan. Tunggu selesai dulu.');
  }

  const routes = {
    'GET /api/status': async () => ({ ...(await status()), login: loginState, job }),

    'POST /api/login': async () => {
      if (!loginState.running) {
        loginState = { running: true, error: null };
        login()
          .then(() => { loginState = { running: false, error: null }; })
          .catch((err) => { loginState = { running: false, error: err.message }; });
      }
      return { started: true };
    },

    'POST /api/preview': async (body) => {
      if (activePreviews >= MAX_CONCURRENT_PREVIEWS) {
        throw new HttpError(429, 'Terlalu banyak preview berjalan bersamaan. Tunggu sebentar.');
      }
      activePreviews++;
      try {
        const query = buildQuery(pickFilters(body.filters));
        const show = Math.min(Math.max(parseInt(body.show, 10) || 20, 1), 100);
        const gmail = await getGmail();
        const ids = await gmail.listIds(query);
        const sample = await mapLimit(ids.slice(0, show), concurrency, (id) => gmail.getMeta(id));
        return { query, count: ids.length, sample };
      } finally {
        activePreviews--;
      }
    },

    'POST /api/trash': async (body) => {
      ensureIdle();
      starting = true;
      try {
        const query = buildQuery(pickFilters(body.filters));
        const limit = parseInt(body.limit, 10) > 0 ? parseInt(body.limit, 10) : Infinity;
        const gmail = await getGmail();
        const ids = (await gmail.listIds(query)).slice(0, limit);
        if (ids.length === 0) throw new HttpError(400, 'Nggak ada email yang cocok.');
        // Hitung ulang di server: kalau jumlahnya beda dari yang diketik, batal.
        if (String(body.confirm ?? '').trim() !== String(ids.length)) {
          throw new HttpError(409, `Jumlah email sekarang ${ids.length}, beda sama angka yang kamu ketik. Cek preview lagi ya.`, { count: ids.length });
        }
        await mkdir(logDir, { recursive: true });
        const logFile = `trash-${new Date().toISOString().replace(/[:.]/g, '-')}.json`;
        await writeFile(join(logDir, logFile), JSON.stringify({ query, ids }, null, 2), { mode: 0o600 });
        return {
          job: startJob(
            'trash',
            ids,
            (id) => gmail.trash(id),
            { logFile },
            gmail.trashBatch ? (chunk) => gmail.trashBatch(chunk) : null,
          ),
        };
      } finally {
        starting = false;
      }
    },

    'POST /api/restore': async (body) => {
      ensureIdle();
      starting = true;
      try {
        const file = String(body.file ?? '');
        if (!LOG_NAME.test(file)) throw new HttpError(400, 'Nama file log nggak valid.');
        let ids;
        try {
          ({ ids } = await readSafeLog(logDir, file));
        } catch (err) {
          if (err instanceof HttpError) throw err;
          throw new HttpError(404, 'File log nggak ketemu.');
        }
        const gmail = await getGmail();
        return {
          job: startJob(
            'restore',
            ids,
            (id) => gmail.untrash(id),
            { logFile: file },
            gmail.untrashBatch ? (chunk) => gmail.untrashBatch(chunk) : null,
          ),
        };
      } finally {
        starting = false;
      }
    },

    'GET /api/logs': async () => {
      let files = [];
      try {
        files = (await readdir(logDir)).filter((f) => LOG_NAME.test(f));
      } catch {
        return { logs: [] };
      }
      const logs = [];
      for (const file of files.sort().reverse()) {
        try {
          const { query, ids } = await readSafeLog(logDir, file);
          logs.push({ file, query, count: ids.length });
        } catch { /* file rusak: lewati */ }
      }
      return { logs };
    },
  };

  return async function handler(req, res) {
    const send = (code, data, type = 'application/json; charset=utf-8', extraHeaders = {}) => {
      res.writeHead(code, {
        'Content-Type': type,
        'Cache-Control': 'no-store',
        'X-Content-Type-Options': 'nosniff',
        'X-Frame-Options': 'DENY',
        'Referrer-Policy': 'no-referrer',
        'Content-Security-Policy': CSP,
        ...extraHeaders,
      });
      res.end(type.startsWith('application/json') ? JSON.stringify(data) : data);
    };
    try {
      // Tolak kalau dibuka lewat nama host lain (cegah DNS rebinding).
      const host = req.headers.host ?? '';
      if (!/^(127\.0\.0\.1|localhost)(:\d+)?$/.test(host)) {
        if (!allowAuthFail()) throw new HttpError(429, 'Terlalu banyak permintaan ditolak. Tunggu sebentar.');
        throw new HttpError(403, 'Host nggak diizinkan.');
      }
      const origin = req.headers.origin;
      if (origin && origin !== `http://${host}`) {
        if (!allowAuthFail()) throw new HttpError(429, 'Terlalu banyak permintaan ditolak. Tunggu sebentar.');
        throw new HttpError(403, 'Origin nggak diizinkan.');
      }
      const path = new URL(req.url, 'http://localhost').pathname;

      if (req.method === 'GET' && path === '/') {
        if (!allowRead()) throw new HttpError(429, 'Terlalu banyak permintaan. Tunggu sebentar.');
        return send(200, html.replace('__TOKEN__', token), 'text/html; charset=utf-8');
      }

      const routeKey = `${req.method} ${path}`;
      const route = routes[routeKey];
      if (!route) throw new HttpError(404, 'Nggak ketemu.');
      // Token acak per sesi (constant-time): website lain nggak bisa nyuruh server ini hapus email.
      if (!tokenMatches(req.headers['x-token'], token)) {
        if (!allowAuthFail()) throw new HttpError(429, 'Terlalu banyak percobaan token salah. Tunggu sebentar.');
        throw new HttpError(403, 'Token nggak valid. Refresh halaman.');
      }
      const allowed = req.method === 'POST' ? allowAction() : allowRead();
      if (!allowed) throw new HttpError(429, 'Terlalu banyak permintaan. Tunggu beberapa detik lalu coba lagi.');
      const body = req.method === 'POST' ? await readJson(req) : {};
      return send(200, await route(body));
    } catch (err) {
      const status = err.status ?? 400;
      const extraHeaders = status === 429 ? { 'Retry-After': String(Math.ceil(windowMs / 1000)) } : {};
      send(status, { error: err.message, ...(err.extra ?? {}) }, 'application/json; charset=utf-8', extraHeaders);
    }
  };
}

export function listen(handler, port) {
  const server = createServer(handler);
  server.headersTimeout = 10_000;
  server.requestTimeout = 30_000;
  server.keepAliveTimeout = 5_000;
  server.maxHeadersCount = 64;
  return new Promise((resolve, reject) => {
    server.once('error', reject);
    server.listen(port, '127.0.0.1', () => resolve(server));
  });
}
