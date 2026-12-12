# Kontribusi ke gmail-cleaner

Makasih udah mau bantu! 🙌 Kontribusi apa pun diterima: laporan bug, ide fitur, perbaikan dokumentasi, atau kode.

## Prinsip project

1. **Aman dulu.** Fitur baru nggak boleh bikin email kehapus tanpa preview & konfirmasi. Jangan tambah scope Gmail yang bisa hapus permanen.
2. **Tanpa dependency.** Pakai modul bawaan Node.js 20+ aja.
3. **Simpel.** Kode sesedikit mungkin yang nyelesaiin masalahnya.

## Lapor bug / usul fitur

Buka [Issue](https://github.com/BagusSedana/gmail-cleaner/issues) dan tulis:
- Perintah yang kamu jalankan (hapus info pribadi)
- Yang kamu harapkan vs yang terjadi
- Versi Node.js (`node --version`) dan OS

> ⚠️ Jangan pernah tempel isi `credentials.json`, `token.json`, atau file `logs/` di issue.

## Kirim perubahan kode

1. Fork repo ini, lalu bikin branch: `git checkout -b fitur-keren`
2. Ubah kodenya, tambahin tes di `test/` kalau perlu
3. Pastikan semua tes lulus:
   ```powershell
   npm test
   ```
4. Commit dengan pesan yang jelas, lalu buka Pull Request
