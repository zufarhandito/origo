# Cetak PDF

Implementasi MVP Windows, 19 November 2026; pembaruan cetak buku (**Booklet**,
**Signature**, **Gutter**, dan **Auto/Manual Duplex**), 6 Desember 2026. Acuan perilaku
dan sumber primer: [riset cetak](research/pdf-printing.md).

Buka **Cetak PDF** dari toolbar, menu Berkas, atau **Ctrl+P**. Pilih semua halaman,
halaman yang sedang dibaca, atau rentang seperti `1-3,5`. Nomor mengikuti susunan
workspace sekarang; duplikat diabaikan dan hasil mengikuti urutan workspace.
Dari split view, Halaman ini mengikuti view yang memanggil perintah.

## Mode Buku (Booklet) & Bolak-balik (Duplex)

Dialog **Cetak PDF** kini mendukung:
- **Tata letak cetak**:
  - **Standar (1 hal/sisi)**: satu halaman PDF per sisi kertas.
  - **Booklet (Buku lipat tengah, 2 hal/sisi)**: secara otomatis mengurutkan halaman
    (*imposition*) kelipatan 4 pada kertas **Landscape** agar tumpukan kertas tinggal
    dilipat di tengah menjadi buku.
- **Mode bolak-balik (Duplex)**:
  - **Satu sisi** (khusus Standar).
  - **Otomatis (Tepi Panjang / Tepi Pendek)**: mengatur properti duplex driver
    (`Duplex.Vertical` / `Duplex.Horizontal`) secara otomatis bila printer mendukung
    `CanDuplex`. Mode Booklet memilih *Tepi Pendek* sebagai default agar sisi belakang
    kertas Landscape tidak terbalik; printer fisik tanpa dukungan `CanDuplex` akan
    menampilkan pesan jelas agar pengguna beralih ke *Manual Terpandu*.
  - **Manual Terpandu (2 tahap)**: untuk printer non-duplex rumahan — Tahap 1 mencetak
    seluruh sisi depan, lalu menampilkan dialog panduan balik kertas sebelum melanjutkan
    Tahap 2 sisi belakang tanpa merender ulang PDF. Secara default urutan sisi belakang
    bersifat **Normal (1→akhir)** karena membalik seluruh tumpukan keluaran *face-up*
    (printer inkjet standar) secara fisik mengembalikan Lembar 1 ke posisi ditarik duluan;
    opsi **Terbalik (akhir→1)** tersedia untuk printer/baki *face-down* (laser) dan
    otomatis menyisipkan sisi belakang kosong pada dokumen berhalaman ganjil agar pasangan
    halaman tidak bergeser.
  - **Sisi Depan / Ganjil saja** dan **Sisi Belakang / Genap saja** untuk cetak parsial.
- **Bundel jilid (Signature)** pada Booklet: *Satu tumpukan* atau dibagi per bundel
  **16 hal (4 lembar)**, **32 hal (8 lembar)**, atau **64 hal (16 lembar)** untuk buku tebal.
- **Arah jilid** (*Jilid Kiri* standar / *Jilid Kanan* untuk Arab/Manga), **Margin jilid
  (Gutter)** (`0 / 5 / 8 / 12 mm`), serta opsi **Garis lipatan cetak** (pratinjau layar
  selalu menampilkan garis lipatan putus-putus sebagai panduan).
- **Ringkasan langsung** di dialog Cetak menghitung jumlah lembar kertas, jumlah bundel,
  dan slot kosong sebelum masuk ke pratinjau.

**Pratinjau cetak** menyiapkan snapshot halaman beserta anotasi/tanda tangan yang
sudah ditempatkan, termasuk perubahan yang belum disimpan. Draft gesture dan UI
pencarian/seleksi tidak dicetak. Jendela cetak menyediakan navigasi preview per sisi
(menampilkan susunan `[Hal. kiri | Hal. kanan]` pada Booklet dan orientasi *Landscape*
secara otomatis), **Printer...** (printer, salinan, properti driver), **Kertas / orientasi...**,
dan **Fit ke area cetak**. Mematikan Fit memakai ukuran fisik 100%; bagian di luar area
cetak dapat terpotong. Kertas dipilih untuk seluruh job, bukan otomatis per halaman.
Pengaturan warna tetap bergantung driver. Batas salinan 99.

Sumber selalu read-only. Cetak tidak mengubah Undo, revisi bersih, atau receipt
Save As. Batal sebelum submit tidak mengirim halaman; setelah submit, halaman yang
sudah masuk spooler mungkin tetap tercetak. Aplikasi tidak membatalkan job lain.
Job fisik sukses berarti diterima antrean, bukan bukti kertas sudah keluar.

## Output virtual dan batas MVP

Microsoft Print to PDF didukung melalui file sementara milik job, lalu picker
Origo meminta **file baru**. Sumber dan tujuan yang sudah ada ditolak; output
divalidasi native dan jumlah halamannya diperiksa sebelum publikasi atomik.
Tidak ada dialog save driver yang bebas menimpa sumber. Output virtual memakai
satu salinan. Printer virtual file lain (XPS, OneNote, Fax, FILE/PORTPROMPT) belum
didukung dan menghasilkan penjelasan. Port hardware dan jaringan yang didukung:
USB, LPT, COM, WSD, DOT4/Bluetooth, port terdaftar `Win32_TCPIPPrinterPort`,
port IPP/HTTP (`http://`, `https://`, `ipp://`, `ipps://` termasuk PaperCut
Mobility Print / Windows IPP Class Driver / CUPS), serta antrean berbagi SMB/UNC
(`\\server\share`). Port file/custom lokal lain yang tidak teridentifikasi tetap
ditolak agar dialog save driver tidak melewati guard Origo.

Semua halaman diraster 150 DPI dengan print intent PDFium; anotasi sumber mengikuti
flag printable/hidden. Hasil Print to PDF berisi gambar halaman, sehingga teksnya
tidak searchable. Gunakan Save As biasa untuk output yang mempertahankan teks.
Maksimum 8192 piksel per sisi / 16 Mi piksel per halaman, 512 MiB PNG sementara,
128 MiB PDF virtual dan budget job 30 menit. Halaman melampaui batas gagal dengan
aman; kualitas tidak diam-diam diturunkan. Preview memuat satu gambar pada satu waktu.

Adapter memakai script managed yang di-embed, Windows PowerShell 5.1 dan .NET
Framework Windows Forms/Drawing/Management. Tidak memerlukan PDF viewer eksternal,
instalasi dependency baru, pemanggilan API perubahan default printer, atau unsafe Rust. Helper
hanya menerima manifest/PNG di direktori sementara milik aplikasi. Kebijakan
Windows yang menolak helper atau komponen printer tidak tersedia akan dilaporkan.

Pengujian virtual tidak membuktikan hasil printer fisik, semua driver, DPI perangkat,
margin, warna atau duplex. Lihat [bukti dan gate](testing.md).
