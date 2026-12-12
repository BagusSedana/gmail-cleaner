# gmail-cleaner

Bersihin email Gmail yang numpuk (terutama yang udah bertahun-tahun), pakai **Gmail API resmi** lewat login Google kamu sendiri. Nggak perlu kasih password ke siapa pun.

Aman by default:
- **Preview dulu**: lihat berapa email & email apa aja yang kena, tanpa ngubah apa pun.
- **Cuma buang ke Trash**, bukan hapus permanen. Gmail otomatis hapus isi Trash setelah 30 hari, jadi masih bisa dibalikin.
- **Email berbintang ⭐ & bertanda "Penting" selalu dilindungi**, nggak bakal kena walaupun cocok sama filter.
- Sebelum buang, kamu harus **ngetik jumlah emailnya** buat konfirmasi.
- Tiap kali buang, daftar email disimpan di folder `logs/` → bisa di-**restore** sekali perintah.
- Tools ini bahkan nggak minta izin "hapus permanen" ke Google (scope-nya cuma `gmail.modify`).

Butuh **Node.js 20+**. Nggak ada `npm install`, nggak ada dependency.

## Setup (sekali aja, ±10 menit)

### 1. Bikin project di Google Cloud
1. Buka https://console.cloud.google.com/ → login pakai akun Gmail yang mau dibersihin.
2. Klik pilihan project di atas → **New Project** → kasih nama bebas (misal `gmail-cleaner`) → **Create**.

### 2. Aktifin Gmail API
Buka **APIs & Services → Library** → cari **Gmail API** → **Enable**.

### 3. Atur layar izin (OAuth consent screen)
1. **APIs & Services → OAuth consent screen** (di versi baru namanya **Google Auth Platform**) → **Get started**.
2. Isi nama app (bebas) + email kamu. Audience: **External**.
3. Di bagian **Audience / Test users** → **Add users** → masukin **alamat Gmail kamu sendiri**.
   App-nya biarin di status **Testing**, nggak usah di-publish.

### 4. Bikin OAuth client
1. **APIs & Services → Credentials** (atau **Clients**) → **Create credentials → OAuth client ID**.
2. Application type: **Desktop app** → **Create**.
3. **Download JSON** → ganti nama jadi `credentials.json` → taruh di folder ini (sebelah `cli.js`).

### 5. Login
```powershell
node cli.js login
```
Browser kebuka → pilih akun → bakal ada peringatan **"Google hasn't verified this app"**. Itu wajar karena app-nya punya kamu sendiri: klik **Continue** → centang izin → **Continue**. Kalau sukses, muncul file `token.json`.

> Catatan: selama app di status Testing, login berlaku ±7 hari. Kalau muncul "Sesi habis", tinggal `node cli.js login` lagi.

## Cara pakai

**Selalu mulai dari `preview`.** Perintah `preview` nggak ngubah apa pun.

```powershell
node cli.js preview --older-than 5y
```

Contoh hasil:
```
Query Gmail: older_than:5y -is:starred -is:important

📬 12840 email cocok.

  2020-11-03  Tokopedia <noreply@tokopedia.com>        Flash sale 11.11 ...
  2020-11-02  LinkedIn <messages-noreply@linkedin.com> Kamu muncul di 5 pencarian ...
  ... dan 12820 email lainnya (tambah --show buat lihat lebih banyak)
```

Kalau udah yakin, ganti `preview` jadi `trash` (filternya sama persis):
```powershell
node cli.js trash --older-than 5y
```
Tools nampilin lagi jumlah + contohnya, lalu minta kamu ngetik angkanya. Ketik selain angka itu = batal.

### Filter
Boleh digabung; email harus cocok **semua** filter yang ditulis.

| Filter | Arti | Contoh |
|---|---|---|
| `--older-than` | Lebih tua dari (y = tahun, m = bulan, d = hari) | `--older-than 3y` |
| `--before` | Sebelum tanggal | `--before 2022-01-01` |
| `--category` | Tab Gmail: `promotions`, `social`, `updates`, `forums` | `--category promotions,social` |
| `--from` | Pengirim (pisah koma = salah satunya) | `--from tokopedia.com,shopee.co.id` |
| `--query` | Query bebas, sama kayak kotak search Gmail | `--query "has:attachment larger:5M"` |

Opsi lain:
- `--show 50` → tampilkan 50 contoh email (default 20).
- `--limit 100` → (khusus `trash`) cuma buang 100 email terbaru dulu. Enak buat coba-coba.

### Contoh resep
```powershell
node cli.js preview --older-than 2y --category promotions,social
```
```powershell
node cli.js preview --before 2020-01-01 --from noreply@shopee.co.id,tokopedia.com
```
```powershell
node cli.js preview --older-than 3y --query "is:unread"
```
```powershell
node cli.js trash --older-than 5y --limit 100
```

> Tips: `--query` bisa pakai semua operator Gmail (`is:unread`, `has:attachment`, `larger:10M`, `subject:invoice`, `-from:bos@kantor.com`, dll). Cara paling gampang: coba dulu query-nya di kotak search Gmail web, kalau hasilnya pas, copy ke `--query`.

### Nyesel? Restore
Setiap `trash` nyimpen file log di `logs/`. Path-nya ditampilkan di akhir proses:
```powershell
node cli.js restore logs/trash-2026-12-12T08-00-00-000Z.json
```
Restore cuma bisa selama emailnya masih di Trash (maks 30 hari).

## Hal yang perlu diketahui
- Email di **Spam & Trash** nggak ikut dihitung.
- Gmail sering otomatis nandain email sebagai **"Penting"**, jadi jumlah yang kena bisa lebih kecil dari yang kamu kira. Itu disengaja biar aman.
- Puluhan ribu email butuh waktu (beberapa menit). Kalau kena limit Google, tools otomatis nunggu & coba lagi.
- `credentials.json`, `token.json`, dan `logs/` itu **rahasia**: jangan di-upload/di-share (udah masuk `.gitignore`).
- Mau putus akses? Buka https://myaccount.google.com/permissions → hapus app-nya, terus hapus `token.json`.

## Tes
```powershell
npm test
```
