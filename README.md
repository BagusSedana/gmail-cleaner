<div align="center">

<img src="assets/banner.svg" alt="gmail-cleaner: bersihin ribuan email lama dalam hitungan menit" width="100%">

# gmail-cleaner

**Bersihin ribuan email Gmail yang numpuk bertahun-tahun, dalam hitungan menit.**<br>
Preview dulu, buang ke Trash, bisa di-restore. Pakai Gmail API resmi, tanpa kasih password ke siapa pun.

[![Node.js](https://img.shields.io/badge/node-%E2%89%A520-339933?style=for-the-badge&logo=nodedotjs&logoColor=white)](https://nodejs.org)
[![Dependencies](https://img.shields.io/badge/dependencies-0-2ea44f?style=for-the-badge)](package.json)
[![License](https://img.shields.io/badge/license-MIT-blue?style=for-the-badge)](LICENSE)
[![Tests](https://img.shields.io/badge/tests-86%20passing-f59e0b?style=for-the-badge)](test)
[![Stars](https://img.shields.io/github/stars/BagusSedana/gmail-cleaner?style=for-the-badge&logo=github&color=f43f5e)](https://github.com/BagusSedana/gmail-cleaner/stargazers)

[![Windows](https://img.shields.io/badge/Windows-0078D6?style=flat-square&logo=windows&logoColor=white)](#-mulai-cepat)
[![macOS](https://img.shields.io/badge/macOS-000000?style=flat-square&logo=apple&logoColor=white)](#-mulai-cepat)
[![Linux](https://img.shields.io/badge/Linux-FCC624?style=flat-square&logo=linux&logoColor=black)](#-mulai-cepat)
[![Bahasa Indonesia](https://img.shields.io/badge/bahasa-Indonesia-red?style=flat-square)](#)

[📸 Tampilan](#-tampilan) · [✨ Fitur](#-fitur) · [🚀 Mulai cepat](#-mulai-cepat) · [⚙️ Setup Google](#%EF%B8%8F-setup-google-sekali-aja-10-menit) · [🧹 Cara pakai](#-cara-pakai) · [🧪 Resep](#-resep-siap-pakai) · [🛡️ Keamanan](#%EF%B8%8F-keamanan--privasi) · [❓ FAQ](#-faq)

</div>

---

## 🤔 Kenapa ada tools ini?

Inbox 30.000+ email, storage Google hampir penuh, isinya promo marketplace dari 2018, notifikasi sosmed, dan newsletter yang nggak pernah dibaca. Hapus manual dari web Gmail itu capek: maksimal 50–100 per halaman, gampang salah centang, dan nggak ada "undo" massal.

**gmail-cleaner** bikin prosesnya jadi 2 langkah: **lihat dulu**, baru **buang**. Kalau nyesel, tinggal satu klik buat balikin semuanya.

## 📸 Tampilan

Jalankan `node cli.js ui`, dashboard-nya kebuka di browser. Desktop muat satu layar, dan di HP otomatis jadi satu kolom.

<p align="center">
  <img src="assets/ui-desktop.png" alt="Dashboard gmail-cleaner di desktop: filter, jumlah email cocok, grafik pengirim, tabel preview, konfirmasi ketik angka, dan riwayat" width="74%">
  &nbsp;
  <img src="assets/ui-mobile.png" alt="Dashboard gmail-cleaner di HP" width="22%">
</p>

<p align="center"><sub>Screenshot pakai data contoh, bukan email asli.</sub></p>

<details>
<summary><b>Lebih suka terminal?</b> Lihat contoh CLI-nya</summary>
<br>
<div align="center">
<img src="assets/demo.svg" alt="Contoh preview dan trash di terminal" width="90%">
</div>
</details>

## ✨ Fitur

| | Fitur | Penjelasan |
|---|---|---|
| 🖥️ | **Tampilan web** | `node cli.js ui` buka dashboard di browser: filter, resep cepat, grafik pengirim, riwayat |
| 👀 | **Preview dulu** | Lihat jumlah + contoh email (tanggal, pengirim, subjek) tanpa ngubah apa pun |
| 🗑️ | **Trash, bukan hapus** | Email cuma dipindah ke Trash (pakai `batchModify` hingga 1.000 email/request). Gmail baru hapus permanen setelah 30 hari |
| ⚡ | **Hemat kuota & auto-retry** | 400× lebih hemat kuota Gmail API dibanding buang satu-per-satu, plus otomatis tunggu & ulang kalau kena limit `403`/`429` |
| ↩️ | **Restore 1 perintah** | Tiap proses buang nyimpen log ID email, jadi bisa dibalikin semuanya |
| ⭐ | **Email penting dilindungi** | Email berbintang & bertanda "Penting" **selalu** dikecualikan |
| ✍️ | **Konfirmasi ketik angka** | Harus ngetik jumlah email yang mau dibuang, biar nggak kepencet |
| 🎯 | **Filter fleksibel** | Umur email, tanggal, tab kategori, pengirim, sampai query Gmail bebas |
| 🧪 | **Mode coba-coba** | `--limit 100` buat buang sedikit dulu sebelum yang besar |
| 🔐 | **Izin minimal** | Cuma minta scope `gmail.modify`: tools ini **nggak bisa** hapus permanen |
| 📦 | **0 dependency** | Cuma butuh Node.js 20+. Nggak ada `npm install` |

## 🔄 Alurnya

```mermaid
flowchart TD
    A[🔑 login<br/>sekali aja] --> B[👀 preview<br/>cek jumlah & contoh]
    B -->|cocok| C[🗑️ trash<br/>ketik angka konfirmasi]
    B -->|belum pas| B2[✏️ ubah filter] --> B
    C --> D[(📄 logs/*.json)]
    C --> E[🗂️ Trash Gmail<br/>30 hari]
    D -->|nyesel?| F[↩️ restore]
    F --> G[📥 balik ke inbox]
    E -->|lewat 30 hari| H[❌ dihapus otomatis<br/>oleh Gmail]
```

## 🚀 Mulai cepat

```powershell
git clone https://github.com/BagusSedana/gmail-cleaner.git
```
```powershell
cd gmail-cleaner
```

### 🖥️ Aplikasi Desktop (Rust / Tauri v2 — tanpa Node.js)

Mau jalanin langsung sebagai aplikasi desktop `.exe` mandiri tanpa buka terminal atau install Node.js?

```powershell
# Rekomendasi: build release hardened (Control Flow Guard + strip + hapus path lokal mesin build)
.\scripts\build-release.ps1

# Atau langsung lewat Cargo:
cd src-tauri
cargo build --release
```

Hasil binary siap pakai ada di `src-tauri/target/release/gmail-cleaner.exe` (untuk membuat installer Windows NSIS/MSI, jalankan `npx @tauri-apps/cli@2 build` dari root repo).

- **Tanpa port HTTP lokal:** antarmuka bicara langsung ke backend Rust lewat IPC Tauri v2 (bukan server `127.0.0.1:3737`).
- **Kredensial lebih aman:** klik **Pilih `credentials.json`** langsung dari dalam aplikasi — client & token OAuth disimpan di **Windows Credential Manager**, bukan file plain-text di folder project, dan otomatis di-`zeroize` dari RAM setelah dipakai.
- **Hardened release:** `#![forbid(unsafe_code)]`, `LTO` + `strip` + `overflow-checks`, Windows Control Flow Guard (`/GUARD:CF`), `/CETCOMPAT`, `/DYNAMICBASE` + `/HIGHENTROPYVA`, `/NXCOMPAT`, `/DEBUG:NONE` (tanpa `.pdb`/`RSDS`), `--remap-path-prefix` (tanpa bocor path lokal), WebView2 `incognito` + DevTools/accelerator/drag-drop nonaktif, serta scrubbing env var `WEBVIEW2_*` saat startup.

### 🌐 Versi Node.js (Web UI & CLI)

1. Taruh `credentials.json` dari Google Cloud di folder ini ([cara dapetinnya ⬇️](#%EF%B8%8F-setup-google-sekali-aja-10-menit))
2. **Buka tampilan web:**
   ```powershell
   node cli.js ui
   ```
   Browser kebuka di `http://127.0.0.1:3737`. Klik **Login Google**, pilih filter atau resep, cek preview, lalu ketik jumlah email buat konfirmasi.

**Lebih suka terminal?** Semua fitur juga ada di CLI:

1. Login sekali:
   ```powershell
   node cli.js login
   ```
2. Lihat dulu email apa aja yang bakal kena:
   ```powershell
   node cli.js preview --older-than 5y
   ```
3. Kalau udah yakin, buang ke Trash:
   ```powershell
   node cli.js trash --older-than 5y
   ```

> [!TIP]
> Pertama kali? Coba dulu `trash --older-than 5y --limit 100`, cek hasilnya di Trash Gmail, baru lanjut yang besar.

## ⚙️ Setup Google (sekali aja, ±10 menit)

Tools ini pakai **OAuth app milik kamu sendiri**, jadi data email nggak lewat server siapa pun selain Google.

### 1. Bikin project di Google Cloud

1. Buka https://console.cloud.google.com/ → login pakai akun Gmail yang mau dibersihin.
2. Klik pilihan project di atas → **New Project** → kasih nama bebas (misal `gmail-cleaner`) → **Create**.

![Membuat New Project gmail-cleaner di Google Cloud Console](assets/setup-1-project.png)

### 2. Aktifin Gmail API

Pastikan project `gmail-cleaner` terpilih di bagian atas, lalu buka **APIs & Services → Library** → cari **Gmail API** → klik **Enable**.

![Mengaktifkan Gmail API di Google Cloud Console](assets/setup-2-gmail-api.png)

### 3. Atur layar izin (Google Auth Platform / OAuth consent screen)

1. Buka **Google Auth Platform** (sebelumnya **APIs & Services → OAuth consent screen**) → **Get started**.
2. Isi nama app (`gmail-cleaner`) + email kamu. Pada bagian **Audience**, pilih **External** → isi **Contact Information** → **Finish / Create**.

![Memilih Audience External di Google Auth Platform](assets/setup-3-audience.png)

3. Masuk menu **Audience** → di bagian **Test users**, klik **+ Add users** → masukkan **alamat Gmail kamu sendiri** → **Save**.
   Biarkan **Publishing status** tetap di **Testing**, nggak usah di-publish.

![Menambahkan email sendiri di bagian Test users dengan status Testing](assets/setup-4-test-users.png)

### 4. Bikin OAuth client & Download JSON

1. Masuk menu **Clients** (atau **APIs & Services → Credentials**) → **+ Create client** (**Create credentials → OAuth client ID**).
2. Pada **Application type**, pilih **Desktop app** → beri nama bebas (misal `gmail-cleaner desktop`) → klik **Create**.

![Membuat OAuth client ID bertipe Desktop app](assets/setup-5-client.png)

3. Pada popup **OAuth client created**, klik **Download JSON** *(simpan file `client_secret_....json` ini dan jangan pernah dibagikan)*.

![Klik Download JSON pada popup OAuth client created](assets/setup-6-download.png)

### 5. Pasang & Login di Aplikasi (3 Klik)

**Aplikasi Desktop (Rust — `gmail-cleaner.exe`):**

![Tombol Pilih credentials.json di pojok kanan atas aplikasi gmail-cleaner](assets/setup-7-desktop-import.png)

1. Klik **Pilih `credentials.json`** di pojok kanan atas → pilih file `client_secret_....json` hasil download dari Google Cloud *(tidak perlu di-rename — otomatis tersimpan aman di Windows Credential Manager; setelah di-import, file JSON hasil download boleh dihapus kalau kamu cuma pakai aplikasi desktop)*.
2. Klik **Login Google** → browser akan terbuka → pilih akun Gmail kamu → jika muncul peringatan **"Google hasn't verified this app"**, klik **Continue** *(wajar karena app OAuth-nya buatan kamu sendiri)* → centang izin Gmail → **Continue**.
3. Setelah status di pojok kanan atas berubah hijau **Tersambung ke Gmail**, klik **Lihat email yang kena** (atau pilih salah satu resep cepat di kolom kiri bawah) untuk mulai preview inbox kamu!

**Versi Node.js / CLI:**
1. Rename file `client_secret_....json` jadi `credentials.json` lalu taruh di folder project (sebelah `cli.js`).
2. Jalankan `node cli.js ui` (lalu klik **Login Google**), atau lewat terminal:
   ```powershell
   node cli.js login
   ```
   Setelah login sukses, akan muncul file `token.json`.

> [!NOTE]
> Selama app di status Testing, login berlaku ±7 hari. Kalau muncul "Sesi habis", tinggal klik **Login ulang** (atau jalankan `node cli.js login` lagi).

## 🧹 Cara pakai

| Perintah | Fungsi | Ngubah email? |
|---|---|:---:|
| `node cli.js ui` | Buka tampilan web di browser (`--port` buat ganti port) | lewat konfirmasi |
| `node cli.js login` | Login akun Google (sekali aja) | ❌ |
| `node cli.js preview [filter]` | Lihat jumlah & contoh email yang cocok | ❌ |
| `node cli.js trash [filter]` | Buang ke Trash (minta konfirmasi dulu) | ✅ |
| `node cli.js restore <log>` | Balikin email dari Trash pakai file log | ✅ |

> [!IMPORTANT]
> **Selalu mulai dari `preview`.** Filter `trash` sama persis dengan `preview`, jadi tinggal ganti kata perintahnya.

### 🎯 Filter

Boleh digabung; email harus cocok **semua** filter yang ditulis.

| Filter | Arti | Contoh |
|---|---|---|
| `--older-than` | Lebih tua dari (`y` tahun, `m` bulan, `d` hari) | `--older-than 3y` |
| `--before` | Sebelum tanggal | `--before 2022-01-01` |
| `--category` | Tab Gmail: `promotions`, `social`, `updates`, `forums` | `--category promotions,social` |
| `--from` | Pengirim (pisah koma = salah satunya) | `--from toko.example,sosmed.example` |
| `--query` | Query bebas, sama kayak kotak search Gmail | `--query "has:attachment larger:5M"` |

| Opsi | Arti |
|---|---|
| `--show 50` | Tampilkan 50 contoh email (default 20) |
| `--limit 100` | (khusus `trash`) cuma buang 100 email terbaru dulu |

> [!TIP]
> `--query` bisa pakai semua [operator pencarian Gmail](https://support.google.com/mail/answer/7190) (`is:unread`, `has:attachment`, `larger:10M`, `subject:invoice`, `-from:bos@kantor.com`, dll). Cara paling gampang: coba dulu query-nya di kotak search Gmail web, kalau hasilnya pas, copy ke `--query`.

## 🧪 Resep siap pakai

| Mau bersihin… | Perintah |
|---|---|
| Promo & sosmed lebih dari 2 tahun | `node cli.js preview --older-than 2y --category promotions,social` |
| Semua email sebelum 2020 | `node cli.js preview --before 2020-01-01` |
| Email lama yang nggak pernah dibuka | `node cli.js preview --older-than 3y --query "is:unread"` |
| Lampiran gede yang makan storage | `node cli.js preview --older-than 1y --query "larger:10M"` |
| Notifikasi dari pengirim tertentu | `node cli.js preview --from noreply@toko.example,notif@sosmed.example` |
| Uji coba aman dulu | `node cli.js trash --older-than 5y --limit 100` |

### ↩️ Nyesel? Restore

Setiap `trash` nyimpen file log di `logs/`, dan path-nya ditampilkan di akhir proses:

```powershell
node cli.js restore logs/trash-2026-12-12T08-00-00-000Z.json
```

> [!WARNING]
> Restore cuma bisa selama emailnya masih di Trash (maks 30 hari). Kalau Trash dikosongin manual, email nggak bisa dibalikin.

## 🛡️ Keamanan & privasi

- 🔑 **Nggak ada password yang diminta atau disimpan.** Login lewat OAuth resmi Google dengan **PKCE (`S256`)** dan **`state` anti-CSRF** (perbandingan *constant-time*), serta validasi `Host` & timeout pada callback loopback.
- 🏠 **Semua jalan di komputer kamu.** Nggak ada server pihak ketiga; koneksi keluar dikunci ke **HTTPS TLS ≥ 1.2 tanpa redirect** ke Google OAuth & Gmail API.
- 🖥️ **Akses lokal saja:** Aplikasi Desktop (Rust) bicara langsung lewat IPC Tauri v2 **tanpa membuka port HTTP lokal**, dengan WebView2 terkunci (`devtools: false`, `incognito: true`, `dragDropEnabled: false`, `browserAcceleratorKeys: false`, `browserExtensionsEnabled: false`, CSP ketat, serta scrubbing env var `WEBVIEW2_*` saat startup). Pada versi web Node.js, server hanya mendengarkan `127.0.0.1`, menolak `Host`/`Origin` asing, memasang CSP + `X-Frame-Options: DENY`, dan memverifikasi token sesi secara *constant-time*.
- 🔐 **Penyimpanan kredensial & memori aman:** Aplikasi Desktop menyimpan OAuth client & token di **Windows Credential Manager** (bukan file teks biasa) dan otomatis menghapus secret dari RAM (`zeroize` / `ZeroizeOnDrop`). Di versi Node.js, `token.json` dan log dibuat dengan permission `0600` serta sudah masuk `.gitignore`. **Jangan pernah di-share.**
- 🛡️ **Hardening binary & anti-eksploitasi:** Backend Rust memakai `#![forbid(unsafe_code)]`, `overflow-checks`, `panic = "abort"`, `LTO`, `strip = "symbols"`, Windows **Control Flow Guard** (`/GUARD:CF`), **ASLR 64-bit** (`/DYNAMICBASE` + `/HIGHENTROPYVA`), **DEP** (`/NXCOMPAT`), **Intel CET** (`/CETCOMPAT`), `/DEBUG:NONE` (tanpa `.pdb`/`RSDS`), dan `scripts/build-release.ps1` menghapus path mesin build lewat `--remap-path-prefix`.
- 🚦 **Rate limiting & anti-flood:** Semua aksi sensitif (`preview`, `trash`, `restore`, `login`, dialog/link) dibatasi dengan *sliding-window rate limiter* dan batas concurrency (`preview` maks 2 paralel, `trash`/`restore` *single-flight*), server Node memasang timeout anti-*Slowloris* & HTTP `429` + `Retry-After` (termasuk pembatasan percobaan token salah), callback OAuth membatasi maks 50 koneksi spam, dan paginasi `list_ids` memutus token halaman yang berulang (*anti infinite loop*).
- 🚫 **Nggak bisa hapus permanen & anti-tamper:** Scope cuma `gmail.modify` (email hanya diberi label `TRASH`, bisa di-restore 30 hari). Nama file & ID email di log restore divalidasi ketat (anti *path traversal*, anti *symlink*, batas ukuran file), peluncur browser tidak memakai shell (*zero command injection*), dan nomor project Google Cloud disensor dari pesan error UI.
- ✂️ **Putus akses kapan aja:** di Aplikasi Desktop klik ikon keluar di pojok kiri bawah (di atas `?`), atau buka https://myaccount.google.com/permissions → hapus app-nya (dan hapus `token.json` jika pakai versi Node.js).

## ❓ FAQ

<details>
<summary><b>Kenapa jumlah email yang kena lebih sedikit dari perkiraan?</b></summary>

Gmail sering otomatis nandain email sebagai **"Penting"**, dan email penting selalu dilindungi. Itu disengaja biar aman. Email di Spam & Trash juga nggak ikut dihitung.
</details>

<details>
<summary><b>Muncul "Google hasn't verified this app". Bahaya nggak?</b></summary>

Nggak. App OAuth-nya kamu bikin sendiri di Google Cloud kamu, jadi wajar belum diverifikasi Google. Klik **Continue**.
</details>

<details>
<summary><b>Berapa lama buat puluhan ribu email? Apakah aman dari limit kuota Gmail?</b></summary>

Biasanya hanya **hitungan detik**. Tools memakai endpoint resmi Gmail **`messages.batchModify`** yang memindahkan hingga **1.000 email per 1 request** (cuma 50 unit kuota per batch — sekitar **400× lebih hemat kuota** dibanding memanggil `/trash` satu-per-satu). Kalau suatu saat inbox sangat besar dan tetap menyentuh batas kuota sementara Google (`403 Quota exceeded`, `429`, atau `5xx`), aplikasi otomatis menunggu dengan *exponential backoff* lalu lanjut lagi.
</details>

<details>
<summary><b>Kalau proses berhenti di tengah jalan (misal internet putus atau kena limit), apakah emailnya hilang?</b></summary>

Nggak. Email yang sudah sempat diproses aman di **Trash Gmail** selama 30 hari dan sudah tercatat di **Riwayat** (bisa dibalikin 1 klik lewat tombol **Balikin** atau `node cli.js restore`). Email sisanya sama sekali belum disentuh — cukup klik **Lihat email yang kena** lagi (yang sudah di Trash tidak akan terhitung ulang), lalu lanjutkan buang sisanya.
</details>

<details>
<summary><b>Bisa dipakai buat Outlook / Yahoo?</b></summary>

Belum. Saat ini khusus Gmail (termasuk Google Workspace).
</details>

<details>
<summary><b>Boleh saya jadikan layanan buat orang lain?</b></summary>

Kodenya MIT, jadi boleh. Tapi kalau dipakai akun orang lain lewat web, app OAuth kamu wajib lolos verifikasi Google, termasuk audit keamanan berbayar, karena izin Gmail termasuk kategori *restricted*. Versi ini dirancang untuk dipakai sendiri.
</details>

## 🗂️ Struktur project

```
gmail-cleaner/
├── cli.js            # entry point CLI Node: ui, login, preview, trash, restore
├── lib/
│   ├── auth.js       # OAuth Google + simpan/refresh token (Node)
│   ├── gmail.js      # panggilan Gmail API (list, batchModify trash/untrash) + auto-retry (Node)
│   ├── query.js      # ubah opsi CLI jadi query Gmail + proteksi email penting
│   └── server.js     # server lokal + API buat tampilan web (token, cek host)
├── scripts/
│   └── build-release.ps1 # skrip build release Windows hardened (--remap-path-prefix + CFG)
├── src-tauri/        # aplikasi desktop Rust (Tauri v2, mandiri tanpa Node.js)
│   ├── Cargo.toml    # konfigurasi crate + profil release (LTO, strip, overflow-checks)
│   ├── .cargo/       # konfigurasi compiler hardening (Control Flow Guard)
│   ├── tauri.conf.json
│   └── src/          # backend Rust murni (query, store, auth, gmail, logs, jobs, commands)
├── ui/
│   └── index.html    # tampilan bersama (dipakai aplikasi desktop Tauri & node cli.js ui)
├── test/             # tes Node pakai node --test
└── assets/           # banner & demo README
```

## 🧪 Tes

```powershell
# Tes Node.js
node --test

# Tes backend Rust (aplikasi desktop)
cd src-tauri
cargo test
```

## 🤝 Kontribusi

Ide, laporan bug, dan PR sangat diterima! Baca [CONTRIBUTING.md](CONTRIBUTING.md) dulu ya.

## 📄 Lisensi

[MIT](LICENSE) © BagusSedana

<div align="center">

<sub>Proyek independen, tidak berafiliasi dengan atau didukung oleh Google. Gmail adalah merek dagang Google LLC.</sub>

<br>

**Kalau tools ini bikin inbox kamu lega, kasih ⭐ ya!**

</div>
