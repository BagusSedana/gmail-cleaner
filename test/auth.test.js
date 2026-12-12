import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { createHash } from 'node:crypto';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { login, validateLaunchUrl } from '../lib/auth.js';

async function startMockTokenServer() {
  const received = [];
  const server = createServer((req, res) => {
    const chunks = [];
    req.on('data', (c) => chunks.push(c));
    req.on('end', () => {
      const body = Buffer.concat(chunks).toString('utf8');
      received.push(new URLSearchParams(body));
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ access_token: 'at-ok', refresh_token: 'rt-ok', expires_in: 3600 }));
    });
  });
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  return { server, url: `http://127.0.0.1:${server.address().port}/token`, received };
}

test('validateLaunchUrl hanya izinkan Google OAuth HTTPS & localhost UI', () => {
  assert.match(validateLaunchUrl('https://accounts.google.com/o/oauth2/v2/auth?x=1'), /^https:\/\/accounts\.google\.com/);
  assert.equal(validateLaunchUrl('http://127.0.0.1:3737'), 'http://127.0.0.1:3737/');
  assert.throws(() => validateLaunchUrl('https://evil.example/?cmd=calc'));
  assert.throws(() => validateLaunchUrl('http://accounts.google.com/'));
  assert.throws(() => validateLaunchUrl('javascript:alert(1)'));
  assert.throws(() => validateLaunchUrl('https://accounts.google.com/\r\ncalc.exe'));
  assert.throws(() => validateLaunchUrl('https://user:pass@accounts.google.com/'));
});

test('login pakai OAuth state + PKCE S256 dan verifikasi code_verifier', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'gc-auth-'));
  const mock = await startMockTokenServer();
  try {
    let openedUrl;
    const loginPromise = login(
      { clientId: 'cid-1', clientSecret: 'sec-1' },
      join(dir, 'token.json'),
      {
        tokenUrl: mock.url,
        timeoutMs: 5000,
        openFn: (u) => { openedUrl = u; },
      },
    );
    await new Promise((r) => setTimeout(r, 30));
    const authUrl = new URL(openedUrl);
    const redirectUri = authUrl.searchParams.get('redirect_uri');
    const state = authUrl.searchParams.get('state');
    const challenge = authUrl.searchParams.get('code_challenge');
    assert.equal(authUrl.searchParams.get('code_challenge_method'), 'S256');
    assert.ok(state.length >= 64);
    assert.ok(challenge.length >= 43);

    const cbRes = await fetch(`${redirectUri}/?code=abc123&state=${state}`);
    assert.equal(cbRes.status, 200);
    assert.equal(cbRes.headers.get('content-security-policy'), "default-src 'none'");

    const token = await loginPromise;
    assert.equal(token.access_token, 'at-ok');
    assert.equal(mock.received.length, 1);
    const verifier = mock.received[0].get('code_verifier');
    assert.equal(createHash('sha256').update(verifier).digest('base64url'), challenge);
  } finally {
    mock.server.close();
    await rm(dir, { recursive: true, force: true });
  }
});

test('login menolak state CSRF salah dan escape error XSS di callback HTML', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'gc-auth-'));
  const mock = await startMockTokenServer();
  try {
    let openedUrl;
    const p1 = login(
      { clientId: 'cid', clientSecret: 'sec' },
      join(dir, 't1.json'),
      { tokenUrl: mock.url, timeoutMs: 5000, openFn: (u) => { openedUrl = u; } },
    );
    const p1Check = assert.rejects(p1, /state tidak cocok/i);
    await new Promise((r) => setTimeout(r, 30));
    const r1 = new URL(openedUrl).searchParams.get('redirect_uri');
    const res1 = await fetch(`${r1}/?code=evil&state=wrong`);
    assert.equal(res1.status, 400);
    await p1Check;

    let openedUrl2;
    const p2 = login(
      { clientId: 'cid', clientSecret: 'sec' },
      join(dir, 't2.json'),
      { tokenUrl: mock.url, timeoutMs: 5000, openFn: (u) => { openedUrl2 = u; } },
    );
    const p2Check = assert.rejects(p2, /Login dibatalkan/);
    await new Promise((r) => setTimeout(r, 30));
    const r2 = new URL(openedUrl2).searchParams.get('redirect_uri');
    const res2 = await fetch(`${r2}/?error=${encodeURIComponent('<script>alert(1)</script>')}`);
    const body2 = await res2.text();
    assert.equal(body2.includes('<script>'), false);
    assert.equal(body2.includes('&lt;script&gt;'), true);
    await p2Check;
  } finally {
    mock.server.close();
    await rm(dir, { recursive: true, force: true });
  }
});

test('login membatalkan callback dengan 429 jika dibanjiri request spam', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'gc-auth-flood-'));
  const mock = await startMockTokenServer();
  try {
    let openedUrl;
    const p = login(
      { clientId: 'cid', clientSecret: 'sec' },
      join(dir, 't.json'),
      { tokenUrl: mock.url, timeoutMs: 5000, maxCallbackRequests: 2, openFn: (u) => { openedUrl = u; } },
    );
    const check = assert.rejects(p, /terlalu banyak/i);
    await new Promise((r) => setTimeout(r, 30));
    const redir = new URL(openedUrl).searchParams.get('redirect_uri');
    assert.equal((await fetch(`${redir}/favicon.ico`)).status, 204);
    assert.equal((await fetch(`${redir}/favicon.ico`)).status, 204);
    assert.equal((await fetch(`${redir}/favicon.ico`)).status, 429);
    await check;
  } finally {
    mock.server.close();
    await rm(dir, { recursive: true, force: true });
  }
});
