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
let telemetry = Arc::new(opskit_axum::Telemetry::new("myapp"));
opskit_axum::observe_pg_pool(&telemetry, &pool);              // fitur sqlx-postgres
let app = routes.layer(axum::middleware::from_fn_with_state(
    telemetry.http_meter(),
    opskit_axum::middleware,
));
// Port internal terpisah: /metrics tidak pernah ikut terbuka di port publik.
opskit_axum::serve("127.0.0.1:9464".parse()?, telemetry.clone(), shutdown_signal()).await?;
```

Metrik milik aplikasi didaftarkan dengan `telemetry.register(name, help, metric)`. Nilai yang hanya bisa dibaca pada saat itu, misalnya isi cache di memori, diisi lewat `telemetry.on_scrape(|| …)`.

Pakai label yang nilainya sedikit, seperti jenis atau status. ID dan pengguna jangan dijadikan label.

## ops.toml

Contoh lengkap dengan komentar ada di [examples/ops.toml](examples/ops.toml). Hanya `[project]` dan `[app]` yang wajib.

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
| `opskit web` | Dashboard di `http://127.0.0.1:7070`, hanya loopback. `?poll` untuk proxy yang memutus SSE, `#http` dan lainnya untuk membuka tab langsung |
| `opskit metrics --grep x` | Nilai metrik sekarang, dengan kuantil histogram |
| `opskit db top --by mean` | Query teratas dari `pg_stat_statements`. Tandanya: `lambat`, `baca-disk`, `file-temp`, `tidak-stabil`, `banyak-baris` |
| `opskit db explain "select …"` | `EXPLAIN ANALYZE` di transaksi read-only yang selalu di-rollback. Query berparameter memakai `GENERIC_PLAN` |
| `opskit db activity` / `locks` / `tables` / `indexes` / `cache` | Keadaan PostgreSQL |
| `opskit db setup` / `reset` | Mengaktifkan atau mengosongkan `pg_stat_statements` |
| `opskit logs -f --level warn` | Log aplikasi, lokal atau lewat SSH |
| `opskit trace <request_id>` | Semua log satu request |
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
