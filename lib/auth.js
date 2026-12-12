// Login OAuth Google (akun kamu sendiri) + simpan/refresh token di token.json.
import { readFile, writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { execFile } from 'node:child_process';
import { createHash, randomBytes, timingSafeEqual } from 'node:crypto';

// gmail.modify: baca + buang ke Trash. Sengaja BUKAN https://mail.google.com/
// (scope itu yang bisa hapus permanen).
export const SCOPE = 'https://www.googleapis.com/auth/gmail.modify';
const TOKEN_URL = 'https://oauth2.googleapis.com/token';
const OAUTH_TIMEOUT_MS = 300_000;
const MAX_CALLBACK_REQUESTS = 50;

export function escapeHtml(s) {
  return String(s ?? '')
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
    .replaceAll("'", '&#39;');
}

export function constantTimeEqual(a, b) {
  const ba = Buffer.from(String(a ?? ''), 'utf8');
  const bb = Buffer.from(String(b ?? ''), 'utf8');
  return ba.length === bb.length && timingSafeEqual(ba, bb);
}

export function createPkcePair() {
  const verifier = randomBytes(32).toString('base64url');
  const challenge = createHash('sha256').update(verifier).digest('base64url');
  return { verifier, challenge };
}

export function validateLaunchUrl(raw) {
  const s = String(raw ?? '').trim();
  if (!s || /[\r\n\0]/.test(s)) throw new Error('URL tidak valid.');
  const u = new URL(s);
  if (u.username || u.password) throw new Error('URL tidak diizinkan.');
  if (u.protocol === 'https:' && u.hostname === 'accounts.google.com') return u.toString();
  if (u.protocol === 'http:' && (u.hostname === '127.0.0.1' || u.hostname === 'localhost')) return u.toString();
  throw new Error('URL tidak diizinkan untuk dibuka otomatis.');
}

export async function loadClient(path) {
  let raw;
  try {
    raw = JSON.parse(await readFile(path, 'utf8'));
  } catch {
    throw new Error(`File ${path} nggak ketemu / rusak. Ikuti langkah "Setup" di README buat download credentials.json.`);
  }
  const c = raw.installed ?? raw.web;
  const clientId = typeof c?.client_id === 'string' ? c.client_id.trim() : '';
  const clientSecret = typeof c?.client_secret === 'string' ? c.client_secret.trim() : '';
  if (!clientId || !clientSecret) throw new Error(`${path} bukan file OAuth client (tipe "Desktop app").`);
  return { clientId, clientSecret };
}

async function tokenRequest(params, tokenUrl = TOKEN_URL) {
  const res = await fetch(tokenUrl, {
    method: 'POST',
    redirect: 'error',
    body: new URLSearchParams(params),
  });
  const data = await res.json();
  if (!res.ok) throw new Error(`Gagal ambil token: ${data.error_description ?? data.error}`);
  const expiresIn = Math.max(Number(data.expires_in) || 3600, 60);
  return { ...data, expires_at: Date.now() + (expiresIn - 60) * 1000 };
}

export function openBrowser(url) {
  const safeUrl = validateLaunchUrl(url);
  if (process.platform === 'win32') {
    execFile(
      'powershell.exe',
      ['-NoProfile', '-NonInteractive', '-WindowStyle', 'Hidden', '-Command', 'Start-Process -FilePath $env:GC_OPEN_URL'],
      { env: { ...process.env, GC_OPEN_URL: safeUrl }, windowsHide: true },
      () => {},
    );
  } else if (process.platform === 'darwin') {
    execFile('open', [safeUrl], () => {});
  } else {
    execFile('xdg-open', [safeUrl], () => {});
  }
}

// Buka browser → kamu login & izinkan → Google balik ke server lokal sementara.
export async function login(
  { clientId, clientSecret },
  tokenPath,
  { openFn = openBrowser, tokenUrl = TOKEN_URL, timeoutMs = OAUTH_TIMEOUT_MS, maxCallbackRequests = MAX_CALLBACK_REQUESTS } = {},
) {
  const server = createServer();
  server.headersTimeout = 10_000;
  server.requestTimeout = 15_000;
  server.maxHeadersCount = 64;
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  const { port } = server.address();
  const redirectUri = `http://127.0.0.1:${port}`;
  const state = randomBytes(32).toString('hex');
  const { verifier, challenge } = createPkcePair();

  const authUrl = 'https://accounts.google.com/o/oauth2/v2/auth?' + new URLSearchParams({
    client_id: clientId,
    redirect_uri: redirectUri,
    response_type: 'code',
    scope: SCOPE,
    access_type: 'offline',
    prompt: 'consent',
    state,
    code_challenge: challenge,
    code_challenge_method: 'S256',
  });

  console.log('Buka link ini kalau browser nggak kebuka otomatis:\n\n' + authUrl + '\n');
  openFn(authUrl);

  const code = await new Promise((resolve, reject) => {
    let settled = false;
    let seenRequests = 0;
    const finish = (err, val) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      server.close();
      if (err) reject(err);
      else resolve(val);
    };
    const timer = setTimeout(
      () => finish(new Error('Waktu login habis. Coba jalankan login lagi.')),
      timeoutMs,
    );

    server.on('request', (req, res) => {
      const sendHtml = (status, body) => {
        res.writeHead(status, {
          'Content-Type': 'text/html; charset=utf-8',
          'Cache-Control': 'no-store',
          'X-Content-Type-Options': 'nosniff',
          'Content-Security-Policy': "default-src 'none'",
          'Referrer-Policy': 'no-referrer',
        });
        res.end(body);
      };
      if (++seenRequests > maxCallbackRequests) {
        sendHtml(429, 'Too Many Requests');
        return finish(new Error('Terlalu banyak permintaan pada callback login. Coba login lagi.'));
      }
      if (req.method !== 'GET') return sendHtml(405, 'Method Not Allowed');
      if (req.headers.host !== `127.0.0.1:${port}`) return sendHtml(403, 'Host tidak diizinkan');
      if (!req.url || !req.url.startsWith('/')) return sendHtml(400, 'Bad Request');

      const url = new URL(req.url, redirectUri);
      const codeParam = url.searchParams.get('code');
      const errorParam = url.searchParams.get('error');
      if (!codeParam && !errorParam) {
        res.writeHead(204);
        return res.end();
      }
      if (errorParam) {
        sendHtml(200, `<h2>Login gagal: ${escapeHtml(errorParam)}</h2>`);
        return finish(new Error(`Login dibatalkan: ${errorParam}`));
      }
      const gotState = url.searchParams.get('state') ?? '';
      if (!constantTimeEqual(gotState, state)) {
        sendHtml(400, '<h2>Permintaan login tidak valid (state mismatch).</h2>');
        return finish(new Error('Permintaan login tidak valid (state tidak cocok).'));
      }
      sendHtml(200, '<h2>Login berhasil ✅ Tab ini boleh ditutup.</h2>');
      finish(null, codeParam);
    });
  });

  const token = await tokenRequest(
    {
      code,
      client_id: clientId,
      client_secret: clientSecret,
      redirect_uri: redirectUri,
      grant_type: 'authorization_code',
      code_verifier: verifier,
    },
    tokenUrl,
  );
  await writeFile(tokenPath, JSON.stringify(token, null, 2), { mode: 0o600 });
  return token;
}

// Kasih fungsi getToken() yang otomatis refresh kalau token udah kadaluarsa.
export async function tokenProvider(client, tokenPath, { tokenUrl = TOKEN_URL } = {}) {
  let token;
  try {
    token = JSON.parse(await readFile(tokenPath, 'utf8'));
  } catch {
    throw new Error('Belum login. Jalankan dulu: node cli.js login');
  }
  let refreshing = null; // biar beberapa request paralel nggak refresh barengan
  async function refresh() {
    if (!token.refresh_token) throw new Error('Sesi habis. Jalankan lagi: node cli.js login');
    const fresh = await tokenRequest(
      {
        refresh_token: token.refresh_token,
        client_id: client.clientId,
        client_secret: client.clientSecret,
        grant_type: 'refresh_token',
      },
      tokenUrl,
    ).catch(() => { throw new Error('Sesi habis. Jalankan lagi: node cli.js login'); });
    token = { ...token, ...fresh, refresh_token: fresh.refresh_token ?? token.refresh_token };
    await writeFile(tokenPath, JSON.stringify(token, null, 2), { mode: 0o600 });
  }
  return async () => {
    if (Date.now() >= token.expires_at) {
      refreshing ??= refresh().finally(() => { refreshing = null; });
      await refreshing;
    }
    return token.access_token;
  };
}
