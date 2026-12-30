# WizTree Android — Design Spec v8 (v0.3.4)

Prinsip: dark utility theme ala alat disk-analyzer profesional. Kontras tinggi,
informasi dulu, ornamen minimal. Semua ukuran dalam **dp** (density-independent),
dikali `scale = winW / 360` (clamp 1.0–3.0) saat render, memakai satu struct
`Layout` yang sama untuk treemap, render, dan hit-test sentuhan.

## 1. Design Tokens

### Warna (0xAARRGGBB, di-swap R/B saat tulis ke buffer RGBA8888)
| Token | Nilai | Pakai |
|---|---|---|
| `bg` | `#14161A` | latar treemap & gap antar tile |
| `surface` | `#1E2228` | header, kartu status |
| `btn-dim` | `#2A2F37` | tombol CANCEL, tombol ikon header & tombol UP nonaktif |
| `btn-border` | `#3E4652` | border tombol kontrol zoom floating |
| `heat-0` | `#4EA8DE` | heatmap dingin (item terkecil) |
| `heat-25` | `#4CC9B0` | heatmap sejuk |
| `heat-50` | `#F4D35E` | heatmap sedang (amber) |
| `heat-75` | `#F78C4A` | heatmap hangat (oranye) |
| `heat-100` | `#E85D5A` | heatmap panas (item terbesar) |
| `accent` | `#FF8C42` | tombol UP aktif, progress, garis aksen, ukuran |
| `sel` | `#F2F4F6` | tile terpilih |
| `txt` | `#F2F4F6` | teks utama terang |
| `txt-dim` | `#9AA3AD` | breadcrumb & teks sekunder terang |
| `txt-dark` | `#14161A` | teks gelap di atas tile & tombol accent |
| `tile-sub` | `#232830` | label ukuran di dalam tile |
| `danger` | `#E5484D` | tombol hapus / hapus permanen |
| `danger-bg` | `#3A1D1F` | latar info bar hapus & konfirmasi kosongkan |
| `restore` | `#3BA56D` | tombol RESTORE di Safety Net |

### Spacing (dp)
| Token | Nilai |
|---|---|
| `gap-tile` | 2 (1dp inset di tiap sisi tile) |
| `pad-s` | 8 |
| `touch-min` | 44 (tombol UP 44×44dp) |
| `hdr-icon` | 40 (tombol toggle view & tombol Trash di header kanan) |
| `list-row` | 64 (tinggi kartu baris pada File Browser List mode) |
| `bottom-inset` | 24 (jarak aman di atas navigation bar sistem) |

### Tipografi (bitmap font 5×7 `u64`, lebar char = 6×scale-font px, tinggi = 7×scale-font px)
| Level | Scale (`sc` = `winW / 360`) | Pakai |
|---|---|---|
| `font_small` | `round(1.5 × sc).max(2)` (3px @720p) | breadcrumb, ukuran, tombol, tile kecil |
| `font_big` | `round(2.0 × sc).max(2)` (4px @720p) | folder aktif di header, tile besar, judul kartu |

Semua teks di-clip ketat ke batas kontainer/tile (`draw_text_clip`) dan di-truncate (`trunc_front` untuk breadcrumb, `trunc_end` untuk nama).

## 2. Layout

```
┌───────────────────────────────────────────────┐
│ header h = 64dp                               │
│ [ < ]  INTERNAL>DOWNLOAD       [≡/⊞] [🗑]    │  ← surface + garis accent 2dp
│        WORK             1.2GB                 │
├───────────────────────────────────────────────┤
│ info bar h = 76dp (hanya saat file sel)       │  ← danger-bg
│ nama_file.zip                          120MB  │
│ [   TO TRASH   ]   [    CANCEL    ]           │
├───────────────────────────────────────────────┤
│                                               │
│  Treemap (heatmap + zoom/pan)                 │
│  atau File Browser List (heatmap cards)       │
│                                               │
├───────────────────────────────────────────────┤
│ bottom inset = 24dp                           │  ← ruang aman di atas nav bar
└───────────────────────────────────────────────┘
```

- **Bahasa UI**: 100% bahasa Inggris (`SCANNING...`, `PERMISSION REQUIRED`, `TAP TO SCAN`, `TO TRASH`, `CANCEL`, `TRASH`, `RESTORE`, `DELETE FOREVER`, `EMPTY`, `DELETE ALL?`, `YES`, `TRASH IS EMPTY`, `EMPTY FOLDER`, dll.).
- **Header (64dp)**: tombol UP kotak 44×44dp di kiri (accent jika bisa naik / keluar dari Trash, `btn-dim` di root); baris 1 breadcrumb parent redup (`trunc_front`), baris 2 nama folder aktif terang (`trunc_end`) + ukuran rata kanan berwarna accent; di kanan terdapat dua tombol ikon 40×40dp:
  - **View Mode Toggle (`mode_btn`)**: beralih instan antara **Treemap** (ikon list) dan **File Browser List** (ikon treemap dengan highlight accent).
  - **Trash / Safety Net (`trash_btn`)**: membuka daftar Safety Net dengan badge jumlah item saat tidak kosong.
- **File Browser (List) Mode (ala ZArchiver + Heatmap WizTree)**: daftar kartu scrollable 64dp yang diurutkan dari ukuran terbesar ke terkecil. Tiap baris memuat:
  - Strip vertikal thermal heat 6dp di sisi kiri + badge kotak 34dp berwarna heatmap (ikon folder mini untuk folder, atau ekstensi 3 huruf kapital seperti `MP4`/`APK`/`ZIP` untuk file; berubah menjadi **ikon centang** berwarna accent saat dipilih).
  - Nama item terang (akhiran `/` untuk folder), metadata redup di bawah (`N ITEMS - XX%` atau `FILE - XX%`), dan ukuran rata kanan berwarna thermal heat.
  - Bar proporsi thermal 3dp di tepi bawah kartu yang memvisualisasikan porsi ukuran item terhadap folder aktif.
  - **Multi-Select (File & Folder)**: tap badge/ikon kiri pada folder atau file (atau tap file mana saja) untuk masuk mode multi-select; saat mode aktif, tap di mana saja pada baris file/folder akan toggle seleksi. Action bar menampilkan jumlah item + total ukuran serta tombol **`TO TRASH`**, **`ALL`/`NONE`**, dan **`CANCEL`**.
- **Info bar hapus (76dp)**:
  - Di **Treemap**: muncul saat 1 file di-tap; baris bawah tombol `TO TRASH` (`danger`) dan `CANCEL` (`btn-dim`).
  - Di **List mode**: muncul saat 1 atau lebih file/folder dipilih; baris atas menampilkan nama (1 item) atau `N SELECTED` + total ukuran, baris bawah tombol `TO TRASH` (`danger`), `ALL`/`NONE` (`btn-dim`), dan `CANCEL` (`btn-dim`). Semua item terpilih dipindahkan aman ke `/storage/emulated/0/.wiztree_trash/`.
- **Safety Net / Trash**: tampilan daftar kartu scrollable untuk semua item di `.wiztree_trash/` (dikecualikan dari scan). Tiap kartu menampilkan nama, lokasi asal, ukuran, tombol `RESTORE` (`restore`, otomatis membuat folder asal & menghindari timpa file), dan `DELETE FOREVER` (`danger`), ditambah bar `EMPTY` dengan konfirmasi 2 langkah (`DELETE ALL? [YES] [CANCEL]`).
- **Treemap**: tinggi = `h - header - accent - infobar - bottom_inset`, semua tile & label di-clip ke area treemap. Warna tile mengikuti **thermal heatmap** berbasis log ukuran relatif di folder aktif (`heat-0` biru sejuk → `heat-100` merah panas). Folder ditandai garis highlight tipis di sisi atas tile + akhiran `/` pada nama.
- **Kontrol Zoom (ala Google Maps, Treemap mode)**: pinch-to-zoom 2 jari (`1x–12x`), geser 1 jari saat zoom aktif, serta tombol floating `+`, `-`, dan tombol reset (`2.5X`) di kanan bawah treemap. Label tile kecil otomatis muncul saat diperbesar.
- **Status kosong / scanning / operasi file (non-blocking)**:
  - Semua operasi I/O berat (`TO TRASH`, `RESTORE`, `DELETE FOREVER`, `EMPTY TRASH`, dan `SCANNING`) berjalan di **background thread** agar input thread tidak pernah terblokir (anti-ANR).
  - Saat operasi berjalan, muncul overlay kartu progres (`MOVING TO TRASH`, `RESTORING`, `DELETING FOREVER`, `EMPTYING TRASH`) lengkap dengan progress bar + hitungan `N / TOTAL ITEMS`, dan saat scan menampilkan hitungan `N ITEMS SCANNED` secara live.
- **Scroll & Performa 60fps**:
  - Render loop berjalan di 60fps (`~16ms`) dengan cached `setBuffersGeometry`, drain semua motion event per frame, dan **fling scroll inertia** (momentum halus saat jari dilepas di List mode maupun Trash).

## 3. Interaksi
| Gesture | Aksi |
|---|---|
| Tap tombol mode (`[≡]` / `[⊞]`) di header | toggle antara **Treemap** dan **File Browser (List)** mode |
| Tap badge kiri baris folder/file (di List mode) | pilih/batal pilih folder atau file (masuk multi-select) |
| Tap baris mana saja (saat multi-select aktif di List) | toggle pilih file atau folder |
| Tap `ALL` / `NONE` (info bar List) | pilih semua / batalkan semua item di folder aktif |
| Tap tile / badan baris folder (saat tidak multi-select) | masuk (drill-down) + reset zoom / scroll |
| Tap tile file (di Treemap) / baris file (di List) | seleksi → tampilkan info bar `TO TRASH` / `CANCEL` |
| Drag vertikal (di List mode) | scroll daftar file/folder |
| Pinch 2 jari / tombol `+` `-` (di Treemap) | zoom in / zoom out treemap (`1x–12x`) |
| Drag 1 jari (di Treemap saat zoom > 1x) | geser (pan) treemap |
| Tap tombol `2.5X` (di Treemap) | reset zoom ke `1x` |
| Tap tombol UP / swipe kiri→kanan (>36dp) | naik satu level (atau keluar dari Trash ke mode sebelumnya) |
| Tap `TO TRASH` (info bar) | pindahkan item ke `.wiztree_trash/` + rescan |
| Tap ikon Trash (kanan header) | buka Safety Net (daftar file terhapus) |
| Tap `RESTORE` / `DELETE FOREVER` (di Trash) | kembalikan ke folder asal / hapus permanen |
| Tap `EMPTY` → `YES` (di Trash) | hapus permanen semua isi Trash |
| Tap `CANCEL` / area lain (saat info bar) | batal seleksi + re-layout |
| Tap area kosong (izin aktif, belum scan) | mulai scan |
