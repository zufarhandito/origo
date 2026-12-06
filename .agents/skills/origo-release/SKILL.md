---
name: origo-release
description: >-
  Release workflow for Origo Preview on Windows using Velopack and GitHub Releases.
  Use this skill whenever the user asks to release Origo, publish a new version,
  "rilis", "riliskan", "up versi", or distribute an update to GitHub Releases so
  all Origo users automatically receive the update notification.
---

# Origo GitHub Release & Auto-Update Skill

Runbook resmi untuk merilis versi baru **Origo Preview** (`Origo.Preview`) ke
**GitHub Releases** (`https://github.com/zufarhandito/origo`) dengan feed
auto-update **Velopack** (termasuk paket delta) agar seluruh pengguna Origo
otomatis menerima notifikasi pembaruan.

> **Penting:** Hanya jalankan skill ini ketika pemilik secara eksplisit meminta
> rilis / *up versi* (sesuai `AGENTS.md`, mode development harian tetap memakai
> build dev tanpa membangun `--release` atau merilis otomatis).

---

## Prasyarat & Keamanan Wajib

1. **Jangan menutup proses atau dokumen pengguna** (`pdf-studio.exe`) secara paksa.
   Jika `target/release/pdf-studio.exe` sedang dikunci proses aktif, bangun ke
   `--target-dir` terisolasi atau minta pemilik menutup aplikasi terlebih dahulu.
2. **Jangan pernah hardcode, mencetak, atau meng-commit token GitHub.** Token
   hanya dibaca dari environment variable `GITHUB_TOKEN` (atau `gh auth token`
   bila `gh` tersedia dan sudah login) dengan izin `contents: write` pada
   `zufarhandito/origo`. Jika tidak tersedia, berhenti dan minta pemilik menyetel
   `$env:GITHUB_TOKEN`.
3. **PDF pengguna, `.research`, `.tools`, `sidecars`, `target`, dan `dist` tetap
   lokal/gitignored** — tidak pernah di-commit ke Git.

---

## Langkah Rilis End-to-End

### 1. Periksa Status Git & Tentukan Versi Target (`X.Y.Z`)

1. Verifikasi branch `main` dan remote `origin` = `https://github.com/zufarhandito/origo.git`:
   ```powershell
   git status -sb
   git remote -v
   ```
   - Jika masih ada perubahan kode fitur yang belum di-commit atau belum di-push
     ke `origin/main`, konfirmasi dulu ke pemilik (atau commit & push sesuai
     cakupan yang disetujui) agar rilis dibangun dari commit `main` yang bersih
     dan ter-push.
2. Tentukan versi target `X.Y.Z`:
   - Cek versi terakhir di `docs/testing.md`, folder `dist/origo-preview-github`,
     `dist/origo-preview`, dan tag remote (`git ls-remote --tags origin`).
   - Jika pemilik tidak menyebut nomor versi spesifik, naikkan angka patch
     (`X.Y.(Z+1)`, mis. `0.1.8` → `0.1.9`) dan pastikan versi tersebut belum
     pernah dirilis di GitHub maupun di `dist/origo-preview-github`.

### 2. Verifikasi Pra-Rilis & Build Release

Aktifkan lingkungan build lokal D: lalu jalankan seluruh gerbang kualitas
(di Windows, jalankan dengan akses lingkungan MSVC yang bekerja):

```powershell
. ./scripts/use-build-environment.ps1
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
cargo test --workspace --locked --offline
cargo build --locked --offline --release -p pdf-studio -p origo-shell-ext
```

- Semua tes dan Clippy (`-D warnings`) **wajib lulus** sebelum pengemasan.
- Jika `apps/desktop/resources/branding` berubah, jalankan juga
  `./scripts/branding-ui-smoke.ps1 -Profile release`.

### 3. Siapkan Catatan Rilis (Release Notes)

Buat berkas catatan rilis Markdown ringkas berbahasa Indonesia di direktori
sementara `.tools/build-temp/release-notes-<X.Y.Z>.md` berdasarkan perubahan
sejak rilis sebelumnya (`git log <prev-commit-or-tag>..HEAD --oneline`), berisi:
- Daftar fitur baru & perbaikan utama yang relevan bagi pengguna.
- Catatan singkat cara update (otomatis melalui notifikasi Origo / **Bantuan →
  Periksa pembaruan** atau unduh `Origo.Preview-preview-Setup.exe`).

### 4. Cek Rilis GitHub Sebelumnya & Jalankan Publikasi Velopack

1. Periksa ketersediaan token GitHub (`$env:GITHUB_TOKEN`; jika kosong dan `gh`
   tersedia, cek apakah `gh auth status` aktif untuk mengambil token ke variabel
   sesi sementara — jika tetap tidak ada, **berhenti dan minta pemilik menyetel
   `$env:GITHUB_TOKEN`**).
2. Periksa apakah sudah ada rilis *preview* sebelumnya di GitHub Releases
   (`https://api.github.com/repos/zufarhandito/origo/releases`):
   - **Sudah ada rilis preview sebelumnya (normal untuk rilis ke-2 dst.)**:
     sertakan `-SyncPrevious` agar Velopack mengunduh metadata/paket sebelumnya
     dan menghasilkan **paket delta `.nupkg`** (menghemat ~85–98% ukuran unduhan
     pengguna).
   - **Rilis pertama di GitHub Releases (belum ada rilis preview sama sekali)**:
     **jangan** sertakan `-SyncPrevious`.
3. Jalankan skrip publikasi resmi (`scripts/publish-preview-github.ps1`) dengan
   `-Upload -Publish` agar rilis langsung terbit sebagai **GitHub Pre-Release**
   (`tag: v<X.Y.Z>-preview`, `channel: preview`) dan feed
   `origo-update-feed.txt = https://github.com/zufarhandito/origo` tertanam di
   dalam paket:

   ```powershell
   . ./scripts/use-build-environment.ps1
   # Rilis ke-2 dst. di GitHub (dengan delta):
   ./scripts/publish-preview-github.ps1 `
     -Version <X.Y.Z> `
     -ExecutablePath target/release/pdf-studio.exe `
     -ReleaseNotes .tools/build-temp/release-notes-<X.Y.Z>.md `
     -SyncPrevious `
     -Upload `
     -Publish

   # (Jika rilis GitHub PERTAMA kali, hapus flag -SyncPrevious.)
   ```

   Skrip ini otomatis menjalankan `package-portable.ps1` + `verify-portable.ps1`
   (audit sidecar QPDF/PDFium/Tesseract, checksum, dan PE imports), menyematkan
   feed HTTPS `https://github.com/zufarhandito/origo`, mengemas Velopack
   (`Origo.Preview-<X.Y.Z>-preview-full.nupkg`, delta `.nupkg`,
   `releases.preview.json`, `RELEASES-preview`, dan `Origo.Preview-preview-Setup.exe`),
   lalu mengunggah dan menerbitkan (`--publish --pre`) ke GitHub Releases.

### 5. Verifikasi Rilis Aktif untuk Seluruh Pengguna

1. Verifikasi rilis benar-benar **published (bukan draft)** dan **pre-release**
   dengan memeriksa GitHub Releases API:
   ```powershell
   $rel = Invoke-RestMethod "https://api.github.com/repos/zufarhandito/origo/releases/tags/v<X.Y.Z>-preview"
   $rel | Select-Object tag_name, name, draft, prerelease, html_url
   $rel.assets | Select-Object name, size
   ```
2. Pastikan aset wajib berikut hadir dan tidak kosong:
   - `releases.preview.json` (dibaca `GithubSource` di `apps/desktop/src/updates.rs`!)
   - `Origo.Preview-<X.Y.Z>-preview-full.nupkg`
   - `Origo.Preview-preview-Setup.exe`
   - `Origo.Preview-<X.Y.Z>-preview-delta.nupkg` *(wajib bila `-SyncPrevious` dipakai)*
3. **Catatan migrasi instalasi lokal lama (jika relevan)**:
   - Pengguna baru yang memasang `Origo.Preview-preview-Setup.exe` dari GitHub
     Releases otomatis memakai feed `https://github.com/zufarhandito/origo` dan
     akan mendapat semua update berikutnya secara otomatis.
   - Cek `%LOCALAPPDATA%\Origo.Preview\current\origo-update-feed.txt` pada mesin
     lokal: jika masih menunjuk ke folder lokal lama (`D:\projects\bpdf\dist\origo-preview`),
     informasikan ke pemilik bahwa instalasi lokal lama perlu sekali saja
     menjalankan `Origo.Preview-preview-Setup.exe` dari rilis GitHub (atau
     dikemas satu kali ke `dist/origo-preview` dengan `-UpdateFeed https://github.com/zufarhandito/origo`
     sebagai jembatan migrasi) agar ikut beralih ke feed GitHub otomatis.
4. *(Opsional)* Jika `crates/shell-ext` atau ikon berubah, informasikan/jalankan
   pembaruan Shell Extension Windows 11 bila diminta:
   ```powershell
   ./scripts/register-shell-ext-dev.ps1 -Profile release -TargetExe "$env:LOCALAPPDATA\Origo.Preview\current\pdf-studio.exe" -SkipBuild
   ```

### 6. Catat Verifikasi di Dokumentasi, Commit, dan Push

1. Tambahkan bagian `## Rilis Origo Preview <X.Y.Z>` di bagian paling atas
   `docs/testing.md` yang mencatat:
   - Ringkasan perubahan yang termasuk dalam rilis.
   - Hasil verifikasi (`cargo fmt`, `cargo clippy`, jumlah unit test per crate).
   - Ukuran & SHA-256 paket penuh, paket delta (serta % penghematan), dan
     `Origo.Preview-preview-Setup.exe`.
   - URL GitHub Release (`https://github.com/zufarhandito/origo/releases/tag/v<X.Y.Z>-preview`)
     serta konfirmasi status `draft: false`, `prerelease: true`, dan keberadaan
     `releases.preview.json`.
2. Stage hanya `docs/testing.md`, buat commit Conventional Commits, dan push ke
   `origin/main`:
   ```powershell
   git add docs/testing.md
   git commit -m "docs(release): record Origo Preview <X.Y.Z> release verification"
   git push origin main
   ```
3. Laporkan hasil akhir ke pemilik dalam bahasa Indonesia:
   - Versi rilis & tautan GitHub Release.
   - Ukuran & SHA-256 paket penuh, delta, dan installer.
   - Status feed auto-update (`releases.preview.json` aktif untuk seluruh pengguna
     yang memakai feed GitHub, plus catatan migrasi bila feed lokal lama terdeteksi).
   - SHA commit dokumentasi dan hasil push aktual.
