# opskit

Alat Rust untuk memantau, men-debug (query, antrean, cache, log), dan men-deploy aplikasi web, terutama Axum + PostgreSQL. Satu binary punya tiga bentuk: CLI, TUI di terminal, dan dashboard web lokal. Semua yang khusus satu project ditulis di file `ops.toml` milik project itu, bukan di kode opskit.

| Crate | Isi |
|---|---|
| `opskit` | Binary: `status`, `db`, `metrics`, `logs`, `trace`, `doctor`, `deploy`, `tui`, `web` |
| `opskit-core` | Inti generik: konfigurasi, parser Prometheus/OpenMetrics, inspektur PostgreSQL, log, deploy |
| `opskit-axum` | Dipasang di aplikasi: registry metrik, middleware HTTP per rute, listener `/metrics` |

## Pasang

```bash
cargo install --git <url-repo-ini> opskit     # atau dari salinan lokal:
cargo install --path crates/opskit
opskit doctor                                  # dari folder project yang punya ops.toml
```

## Menyiapkan aplikasi Axum

```toml
# Cargo.toml aplikasi
opskit-axum = { git = "<url-repo-ini>", features = ["sqlx-postgres"] }
prometheus-client = "0.26"                     # hanya bila mendefinisikan metrik sendiri
```

```rust
let telemetry = Arc::new(
    opskit_axum::Telemetry::new("myapp")
        .with_request_log(opskit_axum::DEFAULT_PER_ROUTE),   // opsional: detail request + query
);
opskit_axum::observe_pg_pool(&telemetry, &pool);              // fitur sqlx-postgres
let app = routes.layer(axum::middleware::from_fn_with_state(
    telemetry.http_meter(),
    opskit_axum::middleware,
));
// Port internal terpisah: /metrics tidak pernah ikut terbuka di port publik.
opskit_axum::serve("127.0.0.1:9464".parse()?, telemetry.clone(), shutdown_signal()).await?;
```

### Detail request dan query (opsional)

Dengan `with_request_log`, listener internal menyimpan request terakhir per rute (bawaan 25) dan menyajikannya di `GET /requests?route=…`. Isinya status, lama, `x-request-id`, query string, header request dan respons, halaman asal, semua query SQL beserta durasi dan jumlah barisnya, serta event WARN/ERROR. Query yang sama persis berulang dalam satu request ditandai, karena itu kemungkinan N+1.

Halaman asal diambil dari header `Referer` (hanya path-nya), jadi request dari SPA bisa dikelompokkan menurut halaman yang sedang dibuka. Nilai `cookie`, `authorization`, `set-cookie`, dan parameter query yang namanya mengandung `token`, `code`, `secret`, `password`, `key`, `state`, atau `signature` disensor sebelum disimpan.

Hasilnya tampil di `opskit web` (menu Request, Query, Peringatan) dan `opskit requests --route "GET /items/{id}" --detail`.

Supaya query tertangkap, pasang `CaptureLayer` di subscriber `tracing` dengan filternya sendiri, dan minta sqlx mengirim event query di level DEBUG:

```rust
use tracing_subscriber::{EnvFilter, Layer, layer::SubscriberExt, util::SubscriberInitExt};

tracing_subscriber::registry()
    .with(tracing_subscriber::fmt::layer().with_filter(EnvFilter::from_default_env()))
    .with(opskit_axum::CaptureLayer.with_filter(opskit_axum::CaptureLayer::filter()))
    .init();

let options = PgConnectOptions::from_str(&url)?.log_statements(log::LevelFilter::Debug);
```

Yang tercatat hanya kerja di task request itu sendiri. Kerja di `tokio::spawn` atau di dalam body stream (SSE) setelah header terkirim tidak ikut tercatat.

Metrik milik aplikasi didaftarkan dengan `telemetry.register(name, help, metric)`. Nilai yang hanya bisa dibaca pada saat itu, misalnya isi cache di memori, diisi lewat `telemetry.on_scrape(|| …)`.

Pakai label yang nilainya sedikit, seperti jenis atau status. ID dan pengguna jangan dijadikan label.

## Menyiapkan aplikasi Laravel

Paket Composer [packages/opskit-laravel](packages/opskit-laravel/README.md) menyediakan `GET /metrics` dan `GET /requests` dengan format yang sama dengan `opskit-axum`, untuk Laravel 10 sampai 12 (PHP 8.2+).

```bash
composer require opskit/opskit-laravel
```

```dotenv
OPSKIT_ENABLED=true
OPSKIT_CACHE_STORE=redis     # PHP-FPM tidak berbagi memori: catatan dan penghitung disimpan di cache
```

Endpoint hanya melayani peer loopback (`REMOTE_ADDR`) dan menolak request yang membawa header proxy. Tetap sajikan dari vhost atau port internal tersendiri. Di `ops.toml`, pakai `laravel_http_requests_total` dan `laravel_http_request_duration_seconds`. Contohnya ada di [examples/ops.laravel.toml](examples/ops.laravel.toml).

Log Laravel (`storage/logs/laravel.log`, format teks bawaan maupun JSON Monolog) dibaca `opskit logs` beserta levelnya. Paket ini menambahkan `request_id` ke konteks log, jadi `opskit trace <id>` juga jalan. Untuk peringatan migrasi saat deploy, isi `[deploy].migrations = "database/migrations"`: file `.php` di sana ikut dihitung.

## ops.toml

Contoh lengkap dengan komentar ada di [examples/ops.toml](examples/ops.toml). Hanya `[project]` dan `[app]` yang wajib.

- `[app].requests_url`: alamat catatan request. Bawaannya diturunkan dari `metrics_url` (`/metrics` → `/requests`).
- `[http]`: nama metrik HTTP. Pakai `<prefix>_http_requests_total` dan `<prefix>_http_request_duration_seconds` bila memakai opskit-axum.
- `[database]`: nama env URL PostgreSQL (bukan URL-nya) dan schema aplikasi.
- `[logs]`: `file` / `journald` / `docker` / `command`.
- `[[panels]]`: metrik khusus project, dengan jenis `gauge` / `counter` / `quantile` / `ratio`. Opsinya `by`, `where`, `warn_above`, dan `warn_below`. Grupnya `overview` / `queues` / `quality`.
- `[deploy]` + `[targets.<nama>]`: lihat di bawah. `targets.<nama>.monitor` menimpa alamat pemantauan untuk target itu, misalnya lewat SSH tunnel.

Field yang salah ketik langsung ditolak saat dimuat. Secret tidak pernah ditulis di file ini.

## Perintah

| Perintah | Isi |
|---|---|
| `opskit status` | Health, p95, error 5xx, database, panel, rute terlambat. Keluar dengan kode 1 bila tidak sehat |
| `opskit tui` | Dashboard terminal. Tab: Ringkas, HTTP, Query (Enter = EXPLAIN), Aktivitas & lock, Antrean & cache, Log |
| `opskit web` | Dashboard di `http://127.0.0.1:7070`, hanya loopback. Menu Request, Query, dan Peringatan menampilkan catatan terbaru di atas dengan jamnya, dikelompokkan per halaman asal atau urut waktu; klik untuk detail (query + rencana, header, log, request lain dari halaman yang sama). `?poll` untuk proxy yang memutus SSE; `#requests`, `#queries`, `#routes`, dan lainnya membuka menu langsung |
| `opskit metrics --grep x` | Nilai metrik sekarang, dengan kuantil histogram |
| `opskit db top --by mean` | Query teratas dari `pg_stat_statements`. Tandanya: `lambat`, `baca-disk`, `file-temp`, `tidak-stabil`, `banyak-baris` |
| `opskit db explain "select …"` | `EXPLAIN ANALYZE` di transaksi read-only yang selalu di-rollback. Query berparameter memakai `GENERIC_PLAN` |
| `opskit db activity` / `locks` / `tables` / `indexes` / `cache` | Keadaan PostgreSQL |
| `opskit db setup` / `reset` | Mengaktifkan atau mengosongkan `pg_stat_statements` |
| `opskit logs -f --level warn` | Log aplikasi, lokal atau lewat SSH |
| `opskit trace <request_id>` | Semua log satu request |
| `opskit requests --route "GET /x/{id}" --detail` | Request terbaru per rute dengan query SQL-nya (butuh `with_request_log`) |
| `opskit slow-queries --by max\|mean\|total\|calls --slow-only` | Query paling lambat dari request terbaru, digabung per teks SQL, dengan rute dan halaman (menu) asalnya serta request terlamanya. Ambang lambat dari `[database].slow_query_ms`. Di `opskit web`: menu Query lambat; menu Query teratas juga menampilkan asal rute/halaman bila query-nya tertangkap |
| `opskit deploy plan\|run\|rollback\|history -t <target>` | Deploy berbasis rilis |

Semua perintah menerima `--json` dan `-t <target>`.

`pg_stat_statements` perlu dimuat server dengan `shared_preload_libraries = 'pg_stat_statements'`, lalu restart PostgreSQL dan jalankan `opskit db setup` sekali.

## Deploy

Struktur di target:

```text
<root>/releases/<20261201T101530Z-sha>/  artefak dari [deploy].artifacts + RELEASE + tautan shared
<root>/current → releases/<id>            dipindah atomik
<root>/shared/                            .env dan file lain yang bertahan antar-rilis
<root>/releases.jsonl                     riwayat
```

Alurnya: preflight, build, kemas, kirim (`scp` untuk target `ssh`), pindahkan symlink, restart, lalu verifikasi `health_url` dengan `curl` dari target. Kalau verifikasi gagal, rilis sebelumnya dipulihkan otomatis.

Migrasi database tidak ikut di-rollback, jadi migrasi baru diperingatkan di `deploy plan`.

Restart berupa perintah bebas, misalnya systemd, `docker compose up -d`, atau skrip di dalam rilis. Target cukup punya `sh`, `tar`, dan `curl`.

## Pengembangan

```bash
cargo test --workspace --all-features      # tes PostgreSQL butuh DATABASE_URL (database sementara per tes)
cargo clippy --workspace --all-targets --all-features -- -D warnings
```
