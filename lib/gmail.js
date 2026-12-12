// Panggilan ke Gmail API resmi. `fetchFn` bisa diganti waktu tes.

const API = 'https://gmail.googleapis.com/gmail/v1/users/me';
export const BATCH_SIZE = 1000;
const MAX_RETRIES = 6;

function isQuotaRateLimit(status, text) {
  if (status !== 403) return false;
  const lower = String(text || '').toLowerCase();
  return (
    lower.includes('ratelimitexceeded') ||
    lower.includes('userratelimitexceeded') ||
    lower.includes('quotaexceeded') ||
    lower.includes('quota exceeded')
  );
}

export function createGmail(getToken, fetchFn = fetch, { baseBackoffMs = 1000 } = {}) {
  async function call(path, init = {}, attempt = 0) {
    const res = await fetchFn(`${API}${path}`, {
      ...init,
      headers: { Authorization: `Bearer ${await getToken()}`, ...init.headers },
    });
    if (res.ok) {
      if (res.status === 204) return {};
      return res.json();
    }
    const text = await res.text();
    // Kena limit (429 / 403 quota) atau server sibuk (5xx): tunggu lalu coba lagi.
    if ((res.status === 429 || res.status >= 500 || isQuotaRateLimit(res.status, text)) && attempt < MAX_RETRIES) {
      await new Promise((r) => setTimeout(r, baseBackoffMs * 2 ** attempt));
      return call(path, init, attempt + 1);
    }
    throw new Error(`Gmail API ${res.status}: ${text}`);
  }

  // Ambil semua ID email yang cocok sama query (tanpa isi email).
  async function listIds(q, onProgress = () => {}) {
    const ids = [];
    let pageToken;
    do {
      const params = new URLSearchParams({ q, maxResults: '500' });
      if (pageToken) params.set('pageToken', pageToken);
      const data = await call(`/messages?${params}`);
      for (const m of data.messages ?? []) ids.push(m.id);
      onProgress(ids.length);
      pageToken = data.nextPageToken;
    } while (pageToken);
    return ids;
  }

  // Ambil pengirim, subjek, tanggal (buat preview).
  async function getMeta(id) {
    const params = new URLSearchParams({ format: 'metadata' });
    for (const h of ['From', 'Subject', 'Date']) params.append('metadataHeaders', h);
    const data = await call(`/messages/${id}?${params}`);
    const header = (name) => data.payload?.headers?.find((h) => h.name === name)?.value ?? '';
    return { id, from: header('From'), subject: header('Subject'), date: header('Date') };
  }

  // Buang ke Trash (bisa dibalikin 30 hari). Nggak ada hapus permanen di tools ini.
  async function trash(id) {
    await call(`/messages/${id}/trash`, { method: 'POST' });
  }

  // Balikin dari Trash.
  async function untrash(id) {
    await call(`/messages/${id}/untrash`, { method: 'POST' });
  }

  // Buang massal ke Trash (maks 1000 ID per request, 50 unit kuota — 400x lebih hemat).
  async function trashBatch(ids) {
    for (let i = 0; i < ids.length; i += BATCH_SIZE) {
      const chunk = ids.slice(i, i + BATCH_SIZE);
      await call('/messages/batchModify', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ ids: chunk, addLabelIds: ['TRASH'] }),
      });
    }
  }

  // Balikin massal dari Trash (maks 1000 ID per request).
  async function untrashBatch(ids) {
    for (let i = 0; i < ids.length; i += BATCH_SIZE) {
      const chunk = ids.slice(i, i + BATCH_SIZE);
      await call('/messages/batchModify', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ ids: chunk, removeLabelIds: ['TRASH'] }),
      });
    }
  }

  return { listIds, getMeta, trash, untrash, trashBatch, untrashBatch };
}

// Jalankan `fn` ke semua item, maksimal `limit` sekaligus.
export async function mapLimit(items, limit, fn) {
  const results = new Array(items.length);
  let next = 0;
  async function worker() {
    while (next < items.length) {
      const i = next++;
      results[i] = await fn(items[i], i);
    }
  }
  await Promise.all(Array.from({ length: Math.min(limit, items.length) }, worker));
  return results;
}
