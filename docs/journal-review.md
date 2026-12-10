# Tinjau Kualitas Jurnal (Journal Quality Review)

Fitur **Tinjau Kualitas Jurnal** memungkinkan pengguna meninjau kualitas puluhan hingga ratusan artikel PDF sekaligus dalam satu layar lokal di Origo tanpa mengunggah berkas PDF ke server mana pun.

## Cara membuka

1. **Windows 11 File Explorer**: klik kanan 1 atau banyak file `.pdf`, atau klik kanan sebuah **folder** berisi PDF → **Origo > Tinjau Kualitas Jurnal…** (mendukung cold start maupun forward IPC ke jendela Origo yang sudah terbuka).
2. **Menu aplikasi Origo**: **Menu > Alat > Tinjau Kualitas Jurnal…**
3. **Layar sambutan**: tombol **Tinjau Jurnal**.

## Arsitektur lokal & privasi

- **Crate `crates/journal` (`pdf-journal`)**:
  - Ekstraksi sinyal halaman pertama secara offline memakai `PdfiumRenderer` (`TextExtractor`): DOI, ISSN/e-ISSN tervalidasi checksum ISO-3297 (dengan filter anti false-positive rentang tahun), tahun terbit, judul artikel, dan tebakan nama jurnal.
  - Katalog lokal SQLite (`<state_dir>/journal-quality.sqlite`) menyimpan tabel **SCImagoJR** (`Q1`–`Q4`, SJR, H-Index, kategori, penerbit, negara), **SINTA** (`S1`–`S6`), serta `paper_cache` berbasis fingerprint file (`bytes` + `mtime_ns`). Jika sebuah jurnal terdaftar di keduanya (misalnya `Q2` + `SINTA 1`), kedua lencana ditampilkan berdampingan.
  - **PDF sumber selalu read-only**: tidak ada penulisan atau perubahan pada PDF asli.
- **Pengayaan online (opt-in eksplisit)**:
  - Tombol **Lengkapi Online** dan **Unduh SCImagoJR…** selalu meminta persetujuan pengguna terlebih dahulu.
  - Permintaan jaringan hanya mengakses host HTTPS terizinkan (`api.openalex.org`, `api.crossref.org`, `www.scimagojr.com`) dan hanya mengirim DOI/judul — byte berkas PDF tidak pernah dikirim.

## Fitur layar tinjauan

- **Manajer Database**: unduh CSV SCImagoJR 1-klik atau impor manual CSV SCImagoJR (`;`/` ,` dengan desimal koma) dan CSV SINTA, lalu pindai ulang otomatis.
- **Filter, pencarian, dan pengurutan instan**: chip ringkasan komposisi (`Semua`, `Q1`, `Q2`, `Q3–Q4`, `SINTA 1–2`, `SINTA 3–6`, `Belum terdeteksi`), kotak pencarian (judul, jurnal, ISSN, DOI, nama file), dan urut berdasarkan `Peringkat`, `Sitasi`, `Tahun`, atau `Nama`.
- **Panel detail & aksi cepat**: klik baris untuk melihat metrik lengkap, membuka PDF langsung di tab Origo (**Buka PDF di Origo**), menyorot file di Explorer (**Tampilkan di File Explorer**), atau membuka halaman pencarian SCImagoJR/SINTA di browser.
- **Ekspor aman (no-overwrite)**: ekspor daftar terfilter ke **CSV** (UTF-8 BOM untuk Excel), tabel **Markdown**, atau **Salin Terfilter…** ke folder baru tanpa menimpa file/folder yang sudah ada.
