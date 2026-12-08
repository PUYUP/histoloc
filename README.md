# histoloc

Menghitung *lines of code* untuk **setiap rilis (tag), setiap hari (commit first-parent terakhir per hari), dan HEAD** dari repo git mana pun, dari commit pertama sampai hari ini.

```
browser ──► histoloc-api (Go + Gin, Svelte ter-embed) ──► PostgreSQL ◄── histoloc-scanner (Rust)
                    │ submit / refresh = INSERT jobs           ▲               │ git fetch (blobless) ─► GitHub dll.
                    └──── SSE progres ◄────────────────────────┘               └ tokei: hitung blob baru saja
```

## Menjalankan

```bash
cp .env.example .env            # isi POSTGRES_PASSWORD (dan GITHUB_TOKEN opsional)
docker compose up -d --build    # http://localhost:8080
docker compose --profile tls up -d --build   # + Caddy HTTPS untuk $DOMAIN
```

Saat start, API menjalankan migrasi dan seed project kurasi (Laravel, Laravel skeleton, Chromium), lalu scheduler mengantre sync. Repo lain bisa di-submit siapa pun dari halaman depan.

Pengembangan lokal (4 terminal): `make dev-db`, `make dev-api`, `make dev-scanner`, `make dev-web` (Vite di :5173, proxy `/api` ke :8080). Test: `make test`.

## Struktur

| Folder | Isi |
|---|---|
| `db/migrations/` | Skema (kontrak antara Go dan Rust) + seed kurasi. Dijalankan oleh API saat start |
| `scanner/` | Rust: `worker` (antrean job), `measure` (PoC tanpa DB), `refs` (hitung tag tanpa download) |
| `api/` | Go/Gin: API publik, validasi URL submit, cooldown refresh, rate limit, SSE, scheduler sync |
| `web/` | SvelteKit (adapter-static) → di-embed ke binary Go |
| `deploy/` | Caddyfile |

## Cara kerja inti (memo berbasis SHA)

1. `git ls-remote` membandingkan tag/HEAD dengan DB (beberapa KB). Tidak ada yang baru berarti selesai.
2. Per snapshot: `fetch --depth=1 --filter=blob:none` mengambil commit + semua tree, tanpa isi file, ke folder sementara.
3. Tree yang SHA-nya sudah ada di `tree_stats` tidak dibuka. Blob baru diambil per batch (`fetch --stdin`), dihitung tokei, disimpan ke `blob_stats`, lalu packfile-nya **langsung dihapus**.
4. Statistik tree baru disimpan, lalu snapshot diagregasi per (komponen, kind, bahasa).
5. Folder sementara dihapus. DB menyimpan angka per SHA, bukan kode.

**Batch + paralel.** Worker mengklaim satu job menurut prioritas, lalu ikut mengambil job lain dari source yang sama (bertetangga dalam waktu). Satu fetch tree dan satu fetch blob dipakai untuk seluruh batch, tapi agregasi akhir tetap dari root tree masing-masing snapshot, sehingga hasilnya identik dengan scan satu per satu (dibuktikan oleh `histoloc-scanner verify`). Ukuran batch = `BATCH_TREE_BUDGET / tree per snapshot` (Laravel 100, Chromium ±2), dibatasi `BATCH_MAX`. `CONCURRENCY` worker berjalan paralel. Kalau batch gagal, setiap snapshot diulang satu per satu.

Memo bersifat global lintas repo (fork dan kode vendored ikut berbagi). `classify::VER` dinaikkan bila engine hitung atau aturan klasifikasi berubah.

Bahasa ditentukan dari nama file (tokei), kecuali `.inc`: PHP, Assembly, C++, dan Bitbake sama-sama memakainya, jadi bahasanya ditentukan dari isi file (`classify::include_language`).

Kind: `src`, `tests`, `vendor`, `docs`, `examples`, `generated`. Aturan direktori terluar menang (`vendor/x/tests/a.php` → vendor). File `.md`/`.mdx` di luar direktori khusus = `docs` (README, changelog, halaman situs dokumentasi); kode di sekitarnya tetap `src`. Aturan ini diterapkan saat hasil dilaporkan, bukan di memo, jadi bisa diatur per source (`sources.markdown_docs`) tanpa menaikkan `VER`. Chromium masih `false`; cara mengaktifkannya ada di `006_markdown_docs.sql`. Konfigurasi per source: `path_prefixes`, `component_root`, `tag_pattern`, `tag_select` (`all|first_per_major|last_per_major`), `sample_daily`, `sample_since/until`, `max_tags`, `priority`, `markdown_docs`, `churn_since`.

## Aturan baris 2: standar git (`sources.line_rules = 2`)

Total baris sebuah proyek = hitungan git: `git diff --numstat --no-renames $(git hash-object -t tree /dev/null) HEAD`. Semua isi repo dihitung, bedanya hanya jenis barisnya. Aturan git (dicek di kode sumber git v2.56.1): semua baris teks dihitung sama, baris terakhir tanpa Enter tetap 1 baris, symlink dan submodule masing-masing 1 baris, file biner (byte NUL di 8.000 byte pertama) tidak punya baris. Satu penyimpangan: tanda di `.gitattributes` diabaikan, karena repo bisa memakainya untuk menyembunyikan file teks.

Setiap baris tepat satu dari empat:
- **kode**: ada sesuatu yang bukan spasi dan bukan komentar
- **komentar**: baris yang tanpanya program tetap berjalan sama: komentar, dan di Python teks yang berdiri sendiri (docstring). Kode di dalam `#if 0` tetap kode.
- **kosong**: hanya spasi
- **teks**: isi file yang bukan program: Markdown, reStructuredText, teks biasa, data uji, file yang bahasanya tidak dikenal

Pembaca per bahasa ada di `scanner/src/lines.rs`, `scripts.rs` dan `langs.rs` (C/C++/Objective-C, Python, Perl, shell, CMake, Make/Automake, YAML, TOML, XML, M4/Autoconf, DCL, Batch, Dockerfile, Emacs Lisp, JSON, Go, Rust, PHP, JavaScript/TypeScript/JSX/TSX, CSS/SCSS/Less). Go: `//go:build`, `//go:embed`, `//line` dan kode C di atas `import "C"` = kode (tanpanya program berubah). Rust: komentar dokumentasi `///` = komentar. PHP: HTML di luar `<?php` = kode (keluaran program), `?>` mengakhiri komentar baris. JSX: teks di dalam elemen = kode. Bahasa lain masih dibaca tokei, dan selisihnya dengan git dimasukkan ke kode supaya total tetap sama. Bahasa ditentukan dari nama file, lalu isinya (shebang, `.in` = bahasa file hasilnya, `.inc`, `.rc`, `.com`). Memo menyimpan hasil per aturan (`ver` = line_rules), jadi sumber dengan aturan 1 tidak terpengaruh.

Uji: `histoloc-scanner verify-lines --repo <clone> [--files]` membandingkan setiap file dengan git. Pembagian kode/komentar diadu dengan alat bahasanya sendiri: clang `-dump-raw-tokens` (C), `tokenize` + `ast` Python 3.15, PPI (Perl), tree-sitter (shell, CMake, YAML, TOML, XML, Make, C++). Hasil 5 Des 2026, kondisi hari ini:

| Repo | File sama dengan git | File sama persis dengan wasit |
|---|---|---|
| curl | 4.635 dari 4.635 | 1.398 dari 1.399 (satu file CMake tidak terbaca penuh oleh tree-sitter) |
| PostgreSQL | 7.768 dari 7.768 | C 2.633/2.635, Perl 420/420, Python 12/12 |
| CPython | 5.796 dari 5.796 | C 1.161/1.161, Python 2.380/2.382 |

Go, Rust, PHP, JavaScript/TypeScript dan CSS (5 Des 2026), diadu dengan go/parser, `token_get_all` PHP 8, Babel 7, tree-sitter (Rust, CSS, SCSS):

| Repo | Bahasa | File sama persis |
|---|---|---|
| golang/go | Go | 12.285/12.295 (10 sisanya file uji yang sengaja tidak valid, tidak terbaca go/parser) |
| laravel/go-framework | Go | 660/660 |
| laravel/framework | PHP | 3.082/3.082 |
| wordpress-develop | PHP, JavaScript, TypeScript, CSS | 3.939/3.939, 521/521, 4/4, 215/215 |
| wordpress (rilis) | PHP, JavaScript (termasuk hasil minify), CSS, SCSS | 2.072/2.072, 723/723, 1.074/1.074, 149/157 (8 sisanya tidak terbaca penuh oleh tree-sitter; dicek manual) |
| nakama | TypeScript, TSX, JavaScript | 1.390/1.390, 394/394, 31/31 |
| koma | Rust, TypeScript, TSX | 1.020/1.020, 343/343, 262/262 |
| laravel/rust-framework | Rust | 776/776 |
| netra-kernel | Assembly GPU AMD, HIP (C++), header C, Python | 199/199 (LLVM `llvm-mc -as-lex`), 106/106 dan 30/30 (clang), 176/176 |

Bitcoin (8 Des 2026), total 959.059 baris = git di 3.099 file:

| Bahasa | Wasit | File sama persis |
|---|---|---|
| C, C++, header, Objective-C++, XPM | clang | 1.581/1.581 |
| Python | `tokenize` + `ast` Python 3.13 | 393/393 |
| Terjemahan Qt (`.ts`, XML), `.ui`/`.qrc`, SVG | tree-sitter XML | 142/142 |
| CMake, shell, Bash, Fish, YAML, TOML, Dockerfile, Rust, Scheme, Nix | tree-sitter | 280/280 |
| Make/Automake | tree-sitter | 50/52 (2 sisanya baris `#` di dalam `define`: isinya dijalankan lewat `$(eval)` atau shell, jadi tetap komentar) |
| Assembly ARM | LLVM `llvm-mc -as-lex` | 2/2 |
| HTML | tree-sitter HTML | 0/1 (selisih 1 baris: komentar CSS di dalam `<style>`, yang tidak dibaca tree-sitter) |

`.ts` yang isinya XML = terjemahan Qt ("Qt Linguist"), bukan TypeScript. SageMath (`.sage`) dibaca sebagai Python; wasit Python menolak sintaks Sage, dicek manual. Bot Bitcoin: `merge-script`, `DrahtBot`.

Flask, FastAPI, Django (8 Des 2026), total = git (36.338, 417.735, 1.124.657 baris):

| Bahasa | Wasit | Flask | FastAPI | Django |
|---|---|---|---|---|
| Python | Python 3.13 | 83/83 | 1.233/1.233 | 2.943/2.943 (1 file uji sengaja tidak valid) |
| JavaScript | Babel 7 | – | 4/4 | 110/110 (1 template Django berakhiran `.js`) |
| HTML + komentar template | tree-sitter HTML/CSS/JS + lexer Django dan Jinja | 20/20 | 5/5 | 371/371 |
| CSS, YAML, TOML, SVG, XML, shell, SQL, Make | tree-sitter | 22/22 | 106/106 | 128/128 |

Template Django dan Jinja: `{# ... #}` dan `{% comment %} ... {% endcomment %}` = komentar (tidak ikut tampil di halaman). File `.po`: baris yang diawali `#` = komentar, menurut format gettext.

Chromium (8 Des 2026), sampel acak hingga 80 file per jenis dari HEAD (3.615 file, 704.894 baris = git):

| Bahasa | Wasit | File sama persis |
|---|---|---|
| C, C++, header, Objective-C/C++, Mojom, WebIDL, ikon vektor, Protobuf | clang | 840/840 |
| Python | Python 3.13 | 80/80 |
| JavaScript, TypeScript | Babel 7 (dengan decorator) | 160/160 |
| HTML, XHTML | tree-sitter HTML/CSS/JS | 316/316 |
| Java, Kotlin, Swift, C#, Rust, JSON, GN, PHP, SQL, XML, XTB, GRD, GLIF, SVG, YAML, TOML, CMake, Perl | tree-sitter / PPI | 1.578/1.578 |
| Shell | tree-sitter | 78/80 (2 sisanya tidak terbaca penuh oleh tree-sitter; dicek manual) |
| PDL | dicek manual (komentar `#`) | 57/57 |

Pembaca baru: GN, JSON dengan komentar `//` dan `/* */`, C# (teks `@"..."`, `$"..."`, `"""..."""`), Protobuf, format XML Chromium (`.xtb`, `.grd`, `.glif`), format bergaya C (`.idl`, `.mojom`, `.icon`), PDL, halaman uji `.xht`/`.xhtml`/`.htm`. Tag HTML yang ditutup `/>` (XHTML) tidak punya isi.

Rails, Neovim, Flutter, Svelte (8 Des 2026), semua file HEAD (751.245 + 1.757.168 + 4.003.948 + 327.914 baris = git):

| Bahasa | Wasit | File sama persis |
|---|---|---|
| Ruby, Rakefile (Rails) | Ripper (Ruby 3.4) | 3.609/3.609 |
| Dart (Flutter) | tree-sitter | 6.704/6.704 |
| Svelte | kompiler Svelte 5.60 (`parse`, modern) | 5.113/5.116 (124 file uji sengaja rusak tidak terbaca kompiler) |
| Lua (Neovim) | tree-sitter | 858/865 |
| Vim script (Neovim) | tree-sitter | 2.043/2.062 |

Semua selisih dicek per baris dan pembaca kita yang benar: Lua, shebang `#!` = komentar (Lua melewati baris itu, sama dengan Python dan shell); Vim, tree-sitter tidak membaca Vim9 (`#` di dalam `def`), `:"`, file keymap (setelah `loadkeymap` atau singkatannya), dan string yang berlanjut ke baris `\` berikutnya, serta menganggap Python/Ruby/Perl di dalam `python3 << EOF` sebagai kode (di sini dibaca dengan pembaca bahasanya, jadi docstring dan `#` = komentar); Svelte, `<script>` di dalam elemen (bukan skrip komponen) dibaca sebagai JavaScript seperti di HTML, komentarnya tetap komentar.

Pembaca baru: Ruby (heredoc `<<~`/`<<-`, `%w[]`/`%r{}` dan sejenisnya, `/regex/` vs pembagian, `?#`, `$'`, `=begin`/`=end`, setelah `__END__` = teks), ERB dan template Thor `.tt` (isi tag = Ruby, `<%# %>` = komentar, teks di sekitarnya dibaca dalam bahasa file hasilnya), Lua (`--[==[ ]==]`), Vim script (Vim9, heredoc `=<<`, Lua/Python/Perl/Ruby di dalamnya), Dart dan Gradle/Groovy (`/* */` bersarang, `${}` di string, `r'...'`), Svelte (skrip, style SCSS/Less, ekspresi `{...}`, komentar di dalam tag). Juga: Gemfile, Podfile, `.gemspec`, `.podspec`, `.ru`, `.builder`, `.jbuilder` = Ruby; `.arb` (terjemahan Flutter) = JSON; `.plist`, `.storyboard`, `.xib`, `.xcscheme`, `.entitlements` = XML; `.pbxproj` = komentar C; `.properties` = komentar `#`/`!`; `.tmpl` = bahasa file hasilnya (seperti `.in`). Cek per baris: `histoloc-scanner line-classes <file>`.

Assembly: dialek GPU AMD (LLVM) dibaca sendiri: `;` dan `//` komentar di mana saja, `#` hanya di awal baris, `/* */`. Dikenali dari isinya (instruksi `s_`/`v_`, direktif `.amdgcn`/`.amdhsa`, atau baris yang diawali `;`). Assembly lain (x86, ARM, Go) masih dibaca tokei. `.hip` = C++, `.amdgcn` = Assembly.

Sumber yang memakai aturan 2: curl, PostgreSQL, CPython (5 Des 2026); Laravel (3 proyek), WordPress (2), Go, Rust, koma, nakama (6 Des 2026). netra-kernel (6 Des 2026); Bitcoin, Flask, FastAPI, Django, Chromium, Rails, Neovim, Flutter, Svelte (8 Des 2026). Memindahkan sumber: set `line_rules = 2`, set snapshot-nya `pending`, churn pair-nya `pending`, lalu antre `sync_source`.

## Churn (baris ditambahkan / dibuang)

Untuk setiap source dengan `sources.churn = true` (bawaan; Chromium mati di pemasangan baru, lihat di bawah) disimpan **mirror blobless** (semua commit + tree, tanpa isi file; laravel/framework ±50 MB) di `/data/mirror`. Job `churn_source` (otomatis setelah setiap sync) menghitung tiga jenis pasangan:

| Jenis | Dibandingkan dengan |
|---|---|
| `commit` | setiap commit first-parent vs first parent-nya (merge = seluruh PR) |
| `prev` | snapshot sebelumnya: harian vs hari sebelumnya, tag vs versi sebelumnya di major yang sama, HEAD vs harian terakhir |
| `major` | rilis stabil pertama tiap major vs milik major sebelumnya |

- `git diff-tree` di mirror memberi daftar file yang berubah tanpa mengunduh isi. Hanya blob yang belum ada di memo yang diunduh, lalu packfile-nya dibuang lagi.
- **+/− baris** dari diff histogram (sama dengan `git diff --numstat --diff-algorithm=histogram`). **Net code/comment/blank** eksak dari tokei (baru − lama).
- File yang dipindah dengan isi **dan bahasa** sama = moved (0 baris). Net-nya pindah dari komponen lama ke komponen baru.
- Memo `blob_diff (old_sha, new_sha)` dipakai bersama lintas commit, rilis, dan repo.
- **Bertahap:** `sources.churn_since` membatasi churn mulai tanggal tertentu. Memundurkannya hanya menambah commit yang belum dihitung (lihat `007_churn_since.sql`).
- **Chromium** dihitung bertahap, setahun demi setahun mundur, dan di histoloc.com sudah lengkap sejak Juli 2008. Di pemasangan baru churn-nya mati karena butuh lebih dari sehari. Mengaktifkannya: beri batas RAM scanner 4 GB, Postgres 3 GB dan `shm_size: 1g` (lewat `docker-compose.override.yml`), lalu set `churn = true` dan `churn_since` setahun ke belakang, dan antre job `churn_source`. Setelah selesai, mundurkan `churn_since` setahun lagi; `NULL` = seluruh sejarah.
- **Disk:** unduhan blob dihapus di akhir tiap putaran, juga saat putaran gagal; sisa proses yang mati dibersihkan saat job berikutnya mulai. Churn berhenti kalau sisa disk di bawah `MIN_FREE_GB` (10).

Verifikasi:
- `histoloc-scanner verify-diff`: 500/500 file yang berubah di sejarah Laravel identik dengan `git diff --numstat`.
- Invarian: Σ net churn semua commit sampai HEAD = LOC HEAD, per (komponen × kind × bahasa). Laravel framework 258/258 kombinasi cocok, Laravel Rust 91/91 dan 25/25.

## Kontributor, aktivitas, hotspot

- **Commit mana yang dihitung untuk orang:** setiap commit **non-merge** yang masuk ke branch utama, baik di jalur utama maupun yang masuk lewat merge PR (`kind = side`), masing-masing dibandingkan dengan parent-nya sendiri. Merge commit **tidak** dikreditkan ke orang yang melakukan merge. Di laravel/framework ada 3.697 merge di jalur utama (2.824 oleh Taylor Otwell); tanpa aturan ini hanya 840 author terlihat, bukan 4.910.
- **Grafik churn proyek** secara default memakai jalur utama (merge = satu perubahan). Pilihan "Per commit" menghitung setiap commit non-merge seperti *code frequency* GitHub. Minggu dimulai hari Minggu.
- **Algoritma diff:** *Histogram* (bawaan Gitea dan Gerrit) adalah hitungan histoloc: per bahasa dan kategori, file dipindah = 0 baris, tanggal UTC. *Myers* (bawaan git, GitHub) dihitung oleh `git diff-tree --numstat` sendiri ke tabel `commit_lines`: semua commit non-merge, semua file, tanpa deteksi rename, tanggal kalender penulis. Hasilnya sama dengan *code frequency* GitHub (uji: `scripts/verify-github.py <url>`; 3 Des 2026: 650 dari 652 minggu di 4 repo persis sama, 2 sisanya karena GitHub melewatkan 3 commit dari dua penulis). Myers tersedia untuk repo utuh di bawah 10.000 commit (batas GitHub juga) dan menjadi tampilan bawaan di sana. Pilihan algoritma dan filter file ada di bagian "Changes" dan berlaku untuk churn, kontributor, aktivitas, dan hotspot (`commit_files` = hasil Myers per file). Jumlah baris kode tidak terpengaruh, dan perbandingan antar rilis selalu Histogram.
- **Identitas:** `.mailmap` repo, lalu union-find atas email ↔ nama yang dinormalisasi ↔ login GitHub noreply (`scanner/src/identity.rs`). Contoh: laravel/framework tidak punya `.mailmap`, dan Taylor Otwell muncul dengan 3 email, yang digabung menjadi satu. Dua orang dengan nama persis sama ikut tergabung (seperti `git shortlog`). Nama yang tampil adalah nama yang paling sering dipakai sepanjang sejarah.
- **Privasi:** email (kunci identitas) tidak pernah keluar dari database. API hanya mengirim nama, hash, dan akun GitHub publik.
- **Link akun GitHub:** dengan `GITHUB_TOKEN` (tanpa izin apa pun), API menanyakan ke GitHub akun pemilik sampai 3 commit per orang (`api/internal/accounts`). Yang dikirim hanya SHA commit publik, dan akun tidak pernah ditebak dari nama. Hasil disimpan di `github_accounts` dan dicek ulang setelah 30 hari.
- **Bot** (`[bot]`, dependabot, github-actions, StyleCI, renovate, …) disembunyikan secara default.
- **AI agent** (Claude, Amp, Cursor, Copilot, Codex, Gemini, Devin, …) diberi label "AI" dan **ditampilkan secara default** (sama seperti GitHub); bisa disembunyikan lewat toggle (`?ai=0`). Dikenali dari alamat commit milik alatnya (`git::ai_tool`), tidak pernah dari nama saja: Claude juga nama orang. Satu alat = satu identitas, apa pun model dan emailnya. AI agent dan bot tidak pernah digabung dengan identitas manusia.
- **Kontribusi AI** (`/api/projects/:id/ai`, badge `?metric=ai`): `churn_pairs.ai_tools` berisi alat yang disebut commit sebagai author, co-author, atau trailer (`Assisted-by`, `Generated-by`, `Ai-Assisted`, `Amp-Thread-ID`, `Claude-Session`) atau baris "Generated with [Claude Code]". Yang dihitung hanya yang tercatat, dan baris yang ditampilkan adalah baris di commit tersebut, bukan baris yang ditulis AI.
- **Commits = author atau co-author** (`Co-authored-by`), dihitung sekali per commit, sama seperti halaman contributors GitHub. Kolom "As author" dan "Co-authored" memberi rinciannya. Baris kode dikreditkan ke author utama (Histogram), atau ke semua co-author juga seperti di GitHub (Myers). Cocok dengan GitHub: laravel/rust-framework Taylor Otwell 1.979 vs 1.978 dan Amp 1.726 vs 1.725 (selisih 1 commit karena waktu sinkronisasi).
- **Daftar di balik grafik Activity dan Code churn:** klik satu bar untuk melihat commit atau kontributor di periode itu (`/api/projects/:id/activity/commits|people`, `/churn/commits`, 50 per halaman), dengan baris +/− tiap commit menurut pilihan Diff dan Files. Filternya sama dengan grafik, jadi totalnya sama dengan angka di bar. Judul commit (`churn_pairs.title`, maksimal 200 huruf) dibaca dari mirror bersama data penulis.
- **File yang dipindah** digabung di hotspot dengan nama sekarang, termasuk riwayat sebelum pindah. Perpindahannya dari deteksi rename git (`commit_edits`), disimpan di `file_names` bersama umur kode. Nama lama yang kini dipakai file lain tidak digabung. Untuk source tanpa umur kode (Chromium), berlaku perkiraan `movedRule`: file lama tampil sendiri dengan keterangan "moved to".
- **Umur kode** (`scanner/src/life.rs`, `/api/projects/:id/life`): setiap baris src + tests diikuti lewat semua commit, dari lahir sampai hilang dari jalur utama. Perubahan tiap commit disimpan sebagai rentang baris tanpa isi (`commit_edits`), jadi hanya commit baru yang diunduh; penelusuran ulangnya hitungan detik. Hasilnya `line_births` dan `line_deaths`. Ketahanan dihitung dengan Kaplan-Meier, dan perbandingan commit yang mencantumkan AI memakai rentang 95% dari resampling per commit. Berlaku untuk repo utuh sampai `sources.life_max` commit (bawaan 100.000). Repo di atas 100.000 commit (Chromium: set `life_max = 5000000`, lalu antre `churn_source`) memakai cara hemat: hanya isi file src + tests yang diunduh, dikerjakan per 90 menit lalu mengantre lagi, ditelusuri ulang paling sering sekali sehari, dan hasilnya disimpan per minggu, bukan per commit (karena itu tanpa perbandingan AI). `sources.life_own` = direktori yang tetap dihitung walau aturannya vendor, misalnya Blink. Uji terhadap `git blame`: `histoloc-scanner verify-life --repo <clone penuh> --branch <branch>` (3 Des 2026: koma 99,76%, nakama 99,91%, Laravel Rust 99,58%, Laravel Go 99,82%, laravel/framework 98,06% baris sama).
- **Kode yang bertahan** (`/api/projects/:id/survivors?years=10`, atau periode penulisan `?from=2008-01&to=2010-12`): dari penelusuran yang sama, `file_ages` menyimpan jumlah baris tiap file hari ini per bulan penulisannya, beserta satu blok dari satu commit (untuk link ke baris itu). Untuk beberapa ratus file tertua isinya dibaca, supaya bloknya bukan cuma kurung tutup, dan 8 baris pertamanya disimpan untuk ditampilkan (`block_text`). Yang dihitung baris yang tidak pernah diubah sama sekali. Apakah masih dijalankan tidak bisa diketahui dari sejarah.
- **Risiko tim** (`/api/projects/:id/risk`): per komponen, siapa yang menambah baris src + tests dalam 24 bulan terakhir pekerjaan (maks. 1.000 baris per commit per komponen, file dipindah = 0, commit AI dihitung untuk orang yang disebutnya), berapa orang yang menulis separuhnya, dan apakah penulis utamanya sudah 180 hari tidak commit. Selalu memakai diff Histogram. Ini ukuran sebaran pengetahuan, bukan kinerja orang.
- **Hotspot:** file yang paling sering diubah (jumlah commit, jumlah orang, +/−), dari tabel `churn_files`. Proyek di atas 300.000 commit (`store.BigProject`) dibaca sekaligus, bukan per commit. Untuk Chromium ini butuh 2–4 menit di latar belakang, lalu hasilnya disimpan.

## Kesehatan perubahan (6 Des 2026)

Statistik tingkat proyek dari data yang sudah ada, tanpa peringkat orang:
- **Ukuran perubahan** (`/api/projects/:id/sizes`): sebaran besar commit/PR per bulan (median, 90%, porsi perubahan raksasa).
- **Rasio tes** (`/api/projects/:id/test-ratio`): baris tests baru dibanding baris src baru, per bulan.
- **Minggu penyederhanaan** (`/api/projects/:id/simplify`): minggu ketika kode src berkurang sementara tes tetap atau bertambah.
- **Kode yang cepat diubah lagi** (bagian umur kode): porsi baris baru per bulan yang sudah diubah atau dibuang dalam 2 dan 4 minggu.
- Grafik churn juga per minggu.

## Cache statistik

Hasil kueri statistik yang butuh 1 detik atau lebih (kontributor, aktivitas, hotspot, churn, garis waktu di project besar) disimpan di memori API dan di tabel `cached_results`, jadi tetap ada setelah restart. Hasil lama langsung ditampilkan, lalu dihitung ulang di latar belakang dalam sekitar semenit kalau churn baru selesai atau programnya berganti versi. Tabelnya boleh dikosongkan kapan saja.

## Berbagi

- **Laporan** `/report/<slug>` (`?lang=id|en`): satu dokumen untuk pembaca non-teknis, bisa dicetak atau disimpan sebagai PDF dari browser. Temuan dan ambang batasnya ada di `web/src/lib/report.js` (fungsi murni, diuji dengan `npm test`), dan ikut dijelaskan di laporannya. Hanya hal yang punya dasar yang ditandai risiko; sisanya informasi.
- **Bahasa dari waktu ke waktu** (`/api/projects/:id/languages?count=own|all`): lima bahasa yang pernah punya porsi terbesar, selebihnya "Other".
- **Badge README:** `/badge/<slug>.svg`, dengan `?metric=lines` (total baris) atau `?metric=growth` (30 hari). Markdown siap salin ada di bagian bawah halaman project.
- **Perbandingan:** `/compare?p=<slug>&p=<slug>`, paling banyak 3 project (garis bisa bersilangan, dan hanya tiga warna pertama yang tetap terbedakan untuk semua orang). `from=start` menyejajarkan hari pertama, `count=own` hanya src + tests.
- **Pratinjau link:** `/og/p/<slug>.png` dan `/og/compare.png?p=...` (1200×630, digambar di Go). Judul, deskripsi, dan tag Open Graph disisipkan ke `index.html` oleh API, karena perayap tidak menjalankan JavaScript. Alamat gambar memuat jumlah baris (`?v=`), jadi aplikasi mengambil gambar baru saat ukurannya berubah. Huruf besar di link (`/p/github.com/WordPress/WordPress`) dikenali juga. Butuh `PUBLIC_URL`.
- **Garis waktu project** (`/api/timeline?slug=`) = jumlah semua repo dalam project; repo pendahulu (Laravel 1-3) berhenti saat penerusnya mulai.

## Login dan profil

- **Penyedia:** GitHub dan GitLab.com (OAuth 2 + PKCE, `api/internal/auth`). Aktif kalau `PUBLIC_URL` dan `*_CLIENT_ID`/`*_CLIENT_SECRET` diisi di `.env`.
- **Daftarkan aplikasinya:**
  - GitHub → Settings → Developer settings → **GitHub Apps** → New. Callback URL `<PUBLIC_URL>/auth/github/callback`, matikan Webhook, tanpa izin apa pun. GitHub App dipilih (bukan OAuth App) supaya nanti bisa diberi izin baca per repo untuk repo privat.
  - GitLab → Preferences → Applications. Redirect URI `<PUBLIC_URL>/auth/gitlab/callback`, scope `read_user`, Confidential.
- **Yang disimpan:** ID akun, username, nama, dan URL foto. Tidak ada email. Access token dipakai sekali untuk membaca profil lalu dibuang. Sesi 30 hari; database hanya menyimpan hash cookie-nya.
- **Satu user, dua akun:** akun kedua dihubungkan dari halaman profil. Akun tidak pernah digabung otomatis berdasarkan email atau nama.
- **Profil** `/u/github/<username>` bersifat publik dan berisi repo yang di-submit. Pemiliknya bisa menghapus repo dari daftar atau menghapus akunnya (statistik repo tetap ada).
- **Submit repo baru wajib login** kalau login aktif, kecuali `ANONYMOUS_SUBMIT=true`. Membaca selalu tanpa login.
- **Pengamanan:** cookie `__Host-` HttpOnly SameSite=Lax, penolakan permintaan lintas situs, CSP dengan hash skrip, HSTS, dan maksimal 3 kueri statistik berat bersamaan.

### Go public lewat Cloudflare Tunnel

Buat tunnel di Cloudflare, arahkan public hostname ke `http://api:8080`, lalu isi `.env`: `TUNNEL_TOKEN=...`, `COMPOSE_PROFILES=tunnel`, `PUBLIC_URL=https://<hostname>`, `TRUSTED_PROXIES=172.16.0.0/12`, dan `API_PORT=127.0.0.1:8080` supaya API hanya bisa dicapai lewat tunnel. Dengan `TRUSTED_PROXIES` terisi, port 8080 tidak boleh terbuka langsung, karena header alamat IP bisa dipalsukan.

## Hasil PoC (2 Des 2026, MacBook, koneksi rumah)

| Pengukuran | Hasil |
|---|---|
| laravel/framework v12.0.0, scan dingin | 2.554 blob, 13 MB diunduh, **4,9 dtk**, disk puncak 2 MB |
| v12.1.0 setelahnya (memo) | 63 blob baru (692 dari memo), 1 MB, **2,1 dtk** |
| Laravel 1 (commit pertama, 8 Jun 2011) | framework di `system/`: 48 file, **2.479 baris kode** |
| Laravel v3.2.14 (`laravel/`) | 21.302 baris kode |
| laravel/framework HEAD (13.x) | 381.292 baris kode, 3.535 file |
| Sejarah commit laravel/laravel (treeless) | 2,2 MB untuk 3.670 commit first-parent |
| Worker end-to-end (386 snapshot) | 0 gagal, rata-rata **2,2 dtk/snapshot**, DB 32 MB |
| Chromium `ls-remote` | 40.175 tag dalam 1,9 dtk; `^\d+\.0\.\d+\.0$` = 7.706; `first_per_major` = **158 milestone** |
| **Chromium HEAD, scan dingin** | 521.439 file, **44,3 juta baris kode**; tree 18 MB (9 dtk); 374.042 blob = 2,43 GB dalam 7,5 mnt (~5,4 MB/dtk); hitung 16,7 dtk CPU; total **8 mnt 18 dtk**; **disk puncak 52 MB; RAM puncak 633 MB** |
| **Chromium, mirror blobless penuh** (HP 8470p i5-3320M, Wi-Fi ±2 MB/dtk) | `main`: 16,4 juta objek, 4,7 GB, 33 mnt 50 dtk; + 40.178 tag: total **5,4 GB**, +10 mnt 41 dtk; RSS puncak satu proses git **1,6 GiB** |
| Chromium, `diff-tree` di mirror | 19.983 commit tersebar di seluruh sejarah dalam 7 dtk (151.912 file berubah); 1.698.514 commit first-parent |
| Chromium, 365 hari terakhir | 207.419 commit first-parent, 1,89 juta perubahan file, 1,65 juta blob unik |
| **Churn Chromium, seluruh sejarah** (laptop yang sama, 3–4 Des 2026) | 1.886.292 perbandingan (1.700.279 commit jalur utama, 185.855 commit di dalam merge), 15,3 juta perubahan file, **0 gagal**. Dua tahun terakhir dihitung lebih dulu; sisanya, 2008 sampai 2024, 22,5 jam (±30 menit–2 jam per tahun). Database jadi **11 GB** untuk semua proyek (`churn_files` 4,7 GB), mirror 5,1 GB |
| Docker idle | scanner 28 MB, API 9 MB, Postgres 54 MB |
| **Batch + paralel** (2 worker, batch adaptif) | 2.788 snapshot dalam 2 menit (**±23/dtk**, sebelumnya ±0,55/dtk, ±40×). RAM scanner 366 MB |
| **Churn semua source** (20.014 pasangan, 99 ribu diff unik) | ±4–6 menit, 0 gagal; mirror total 70 MB |
| **Golden test** (`verify`, batch vs per-snapshot) | framework 384/384 dan Laravel 1–3 33/33 **identik**; batch 77 ms/snapshot dengan memo kosong vs 1.831 ms |

Kesimpulan: menghitung ukuran Chromium muat di VPS 2 vCPU / 4 GB / 60 GB; bottleneck-nya bandwidth unduh blob, bukan CPU, RAM, atau disk. Churn seluruh sejarahnya dijalankan di mesin 16 GB dengan batas RAM di atas.

## Backup

`scripts/backup.sh` membuat `~/histoloc-backup/histoloc-YYYY-MM-DD.dump` (pg_dump terkompresi, 1,2 GB untuk database 11 GB, ±3 menit) sekali sehari setelah pukul 3 dan menyimpan 7 yang terakhir. Dump dibaca sampai habis dan jumlah tabelnya dicek sebelum dianggap berhasil. Jalankan dari cron tiap jam, supaya hari saat server mati di malam hari tersusul:

```
17 * * * * $HOME/histoloc/scripts/backup.sh >/dev/null 2>&1
```

`scripts/backup.sh status` menampilkan isi dan hasil terakhir. Mirror repo tidak ikut karena bisa di-clone lagi. `config.tar.gz` berisi `.env` (rahasia) dan tidak pernah dikirim keluar.

**Salinan di luar server:** buat remote rclone bernama `histoloc-backup`, misalnya Google Drive dengan scope `drive.file` (rclone hanya bisa melihat file buatannya sendiri). Dump lalu dikirim juga ke folder `histoloc` di sana, 5 terakhir disimpan, dibatasi 400 KB/dtk.

**Memulihkan** (diuji 4 Des 2026: 11 menit, isi identik):

```
docker compose stop api scanner
docker compose exec -T postgres psql -U histoloc -d postgres -c 'DROP DATABASE histoloc WITH (FORCE)' -c 'CREATE DATABASE histoloc'
docker compose exec -T postgres pg_restore -U histoloc -d histoloc --no-owner --exit-on-error < ~/histoloc-backup/histoloc-YYYY-MM-DD.dump
docker compose up -d
```

## Belum dikerjakan / langkah berikutnya

1. Mode "repo hangat" (blobless clone permanen per source) untuk repo kecil belum dibuat. Setelah batching, kebutuhannya kecil.
2. **Biaya inkremental antar milestone Chromium belum diukur**: `make poc-chromium-two`.
3. `tree_entries` berkedalaman terbatas (untuk treemap/diff antar tag) belum ada.
4. Chromium masih memakai aturan lama untuk Markdown (`sources.markdown_docs = false`), dan Blink (`third_party/blink`) dihitung sebagai vendor di semua statistik kecuali umur kode.
5. Rate limit submit masih di memori (per user, atau per IP tanpa login). Ukuran repo di luar GitHub tidak bisa dicek sebelum di-clone.
6. Repo privat belum didukung (fase 2).
7. File di atas 5 MB tetap terunduh tapi dihitung 0 baris. File tanpa ekstensi yang bergantung pada shebang tidak terdeteksi bahasanya.
8. Admin UI untuk source kurasi belum ada (sementara lewat SQL).
