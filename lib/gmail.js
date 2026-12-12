// Panggilan ke Gmail API resmi. `fetchFn` bisa diganti waktu tes.

const API = 'https://gmail.googleapis.com/gmail/v1/users/me';

export function createGmail(getToken, fetchFn = fetch) {
  async function call(path, init = {}, attempt = 0) {
    const res = await fetchFn(`${API}${path}`, {
      ...init,
      headers: { Authorization: `Bearer ${await getToken()}`, ...init.headers },
    });
    // Kena limit / server lagi sibuk: tunggu lalu coba lagi.
    if ((res.status === 429 || res.status >= 500) && attempt < 5) {
      await new Promise((r) => setTimeout(r, 1000 * 2 ** attempt));
      return call(path, init, attempt + 1);
    }
    if (!res.ok) throw new Error(`Gmail API ${res.status}: ${await res.text()}`);
    return res.json();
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

  return { listIds, getMeta, trash, untrash };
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
