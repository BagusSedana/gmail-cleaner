// Ubah opsi CLI jadi query pencarian Gmail (sama kayak kotak search Gmail).

// Selalu ditempel: email berbintang & "Penting" nggak pernah kena.
export const PROTECT = '-is:starred -is:important';

const CATEGORIES = ['promotions', 'social', 'updates', 'forums', 'primary'];

function list(value) {
  return String(value).split(',').map((s) => s.trim()).filter(Boolean);
}

function anyOf(key, values) {
  const parts = values.map((v) => `${key}:${v}`);
  return parts.length === 1 ? parts[0] : `(${parts.join(' OR ')})`;
}

export function buildQuery(opts = {}) {
  const parts = [];

  if (opts['older-than']) {
    const v = opts['older-than'];
    if (!/^\d+[dmy]$/.test(v)) throw new Error(`--older-than harus kayak 3y, 6m, atau 90d (dapat: "${v}")`);
    parts.push(`older_than:${v}`);
  }
  if (opts.before) {
    const v = opts.before;
    if (!/^\d{4}[/-]\d{1,2}[/-]\d{1,2}$/.test(v)) throw new Error(`--before harus format 2022-01-01 (dapat: "${v}")`);
    parts.push(`before:${v.replaceAll('-', '/')}`);
  }
  if (opts.category) {
    const cats = list(opts.category).map((c) => c.toLowerCase());
    const bad = cats.filter((c) => !CATEGORIES.includes(c));
    if (bad.length) throw new Error(`Kategori nggak dikenal: ${bad.join(', ')}. Pilihan: ${CATEGORIES.join(', ')}`);
    if (cats.length) parts.push(anyOf('category', cats));
  }
  if (opts.from) {
    const senders = list(opts.from);
    if (senders.length) parts.push(anyOf('from', senders));
  }
  if (opts.query) parts.push(`(${opts.query})`);

  // Tanpa filter = semua email. Tolak, biar nggak kebablasan.
  if (parts.length === 0) {
    throw new Error('Kasih minimal satu filter: --older-than, --before, --category, --from, atau --query');
  }

  return `${parts.join(' ')} ${PROTECT}`;
}
