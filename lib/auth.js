// Login OAuth Google (akun kamu sendiri) + simpan/refresh token di token.json.
import { readFile, writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { exec } from 'node:child_process';

// gmail.modify: baca + buang ke Trash. Sengaja BUKAN https://mail.google.com/
// (scope itu yang bisa hapus permanen).
export const SCOPE = 'https://www.googleapis.com/auth/gmail.modify';
const TOKEN_URL = 'https://oauth2.googleapis.com/token';

export async function loadClient(path) {
  let raw;
  try {
    raw = JSON.parse(await readFile(path, 'utf8'));
  } catch {
    throw new Error(`File ${path} nggak ketemu / rusak. Ikuti langkah "Setup" di README buat download credentials.json.`);
  }
  const c = raw.installed ?? raw.web;
  if (!c?.client_id || !c?.client_secret) throw new Error(`${path} bukan file OAuth client (tipe "Desktop app").`);
  return { clientId: c.client_id, clientSecret: c.client_secret };
}

async function tokenRequest(params) {
  const res = await fetch(TOKEN_URL, { method: 'POST', body: new URLSearchParams(params) });
  const data = await res.json();
  if (!res.ok) throw new Error(`Gagal ambil token: ${data.error_description ?? data.error}`);
  return { ...data, expires_at: Date.now() + (data.expires_in - 60) * 1000 };
}

export function openBrowser(url) {
  const cmd = process.platform === 'win32' ? `start "" "${url}"` : process.platform === 'darwin' ? `open "${url}"` : `xdg-open "${url}"`;
  exec(cmd, () => {});
}

// Buka browser → kamu login & izinkan → Google balik ke server lokal sementara.
export async function login({ clientId, clientSecret }, tokenPath) {
  const server = createServer();
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  const redirectUri = `http://127.0.0.1:${server.address().port}`;

  const authUrl = 'https://accounts.google.com/o/oauth2/v2/auth?' + new URLSearchParams({
    client_id: clientId,
    redirect_uri: redirectUri,
    response_type: 'code',
    scope: SCOPE,
    access_type: 'offline',
    prompt: 'consent',
  });

  console.log('Buka link ini kalau browser nggak kebuka otomatis:\n\n' + authUrl + '\n');
  openBrowser(authUrl);

  const code = await new Promise((resolve, reject) => {
    server.on('request', (req, res) => {
      const url = new URL(req.url, redirectUri);
      const code = url.searchParams.get('code');
      const error = url.searchParams.get('error');
      if (!code && !error) return res.end();
      res.setHeader('Content-Type', 'text/html; charset=utf-8');
      res.end(code ? '<h2>Login berhasil ✅ Tab ini boleh ditutup.</h2>' : `<h2>Login gagal: ${error}</h2>`);
      server.close();
      code ? resolve(code) : reject(new Error(`Login dibatalkan: ${error}`));
    });
  });

  const token = await tokenRequest({
    code, client_id: clientId, client_secret: clientSecret, redirect_uri: redirectUri, grant_type: 'authorization_code',
  });
  await writeFile(tokenPath, JSON.stringify(token, null, 2));
  return token;
}

// Kasih fungsi getToken() yang otomatis refresh kalau token udah kadaluarsa.
export async function tokenProvider(client, tokenPath) {
  let token;
  try {
    token = JSON.parse(await readFile(tokenPath, 'utf8'));
  } catch {
    throw new Error('Belum login. Jalankan dulu: node cli.js login');
  }
  let refreshing = null; // biar beberapa request paralel nggak refresh barengan
  async function refresh() {
    if (!token.refresh_token) throw new Error('Sesi habis. Jalankan lagi: node cli.js login');
    const fresh = await tokenRequest({
      refresh_token: token.refresh_token, client_id: client.clientId, client_secret: client.clientSecret, grant_type: 'refresh_token',
    }).catch(() => { throw new Error('Sesi habis. Jalankan lagi: node cli.js login'); });
    token = { ...token, ...fresh };
    await writeFile(tokenPath, JSON.stringify(token, null, 2));
  }
  return async () => {
    if (Date.now() >= token.expires_at) {
      refreshing ??= refresh().finally(() => { refreshing = null; });
      await refreshing;
    }
    return token.access_token;
  };
}
