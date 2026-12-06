# opskit-laravel

Paket Composer agar aplikasi Laravel (PHP 8.2+, Laravel 10, 11, 12) bisa dipantau `opskit`. Isinya sama dengan `opskit-axum` untuk Axum:

- `GET /metrics`: metrik HTTP dalam format OpenMetrics, yaitu `laravel_http_requests_total{method,route,status}` dan histogram `laravel_http_request_duration_seconds`.
- `GET /requests?route=…&limit=…` dan `GET /requests/{seq}`: request terbaru per rute, lengkap dengan query SQL, peringatan, dan header. Bentuk JSON-nya sama persis dengan `RequestRecord` di `opskit-core`.
- Header `X-Request-Id` di setiap respons. Nilainya diambil dari request bila ada, selain itu UUID baru. Nilai yang sama ikut di setiap baris log (`request_id`), jadi `opskit trace <id>` bisa menemukannya.

## Pasang

```bash
composer require opskit/opskit-laravel        # atau repository "path" ke packages/opskit-laravel
php artisan vendor:publish --tag=opskit-config  # opsional: salin config/opskit.php
```

Provider terdaftar otomatis lewat package discovery. Tanpa `OPSKIT_ENABLED=true`, paket ini tidak memasang apa pun.

```dotenv
OPSKIT_ENABLED=true
OPSKIT_CACHE_STORE=redis          # disarankan; kosong = store cache bawaan aplikasi
# OPSKIT_METRICS_PREFIX=laravel
# OPSKIT_PATH=                    # mis. /_opskit bila /metrics sudah dipakai aplikasi
# OPSKIT_ALLOWED_IPS=127.0.0.1,::1
# OPSKIT_REQUESTS=true            # false = hanya metrik, /requests 404
# OPSKIT_PER_ROUTE=25
```

Bila memakai `php artisan route:cache`, jalankan ulang setelah mengubah `OPSKIT_ENABLED` atau `OPSKIT_PATH`. Rute opskit hanya ikut di-cache bila sedang aktif.

Lalu di `ops.toml` project:

```toml
[app]
base_url = "http://127.0.0.1:8000"
health = "/up"
metrics_url = "http://127.0.0.1:8081/metrics"   # vhost internal, lihat "Keamanan"

[http]
requests = "laravel_http_requests_total"
duration = "laravel_http_request_duration_seconds"
```

`requests_url` tidak perlu ditulis. opskit menurunkannya dari `metrics_url` dengan mengganti `/metrics` menjadi `/requests`, jadi kedua endpoint selalu berada di bawah awalan yang sama. Contoh lengkap ada di [examples/ops.laravel.toml](../../examples/ops.laravel.toml).

## Cara kerja

- Middleware `RecordRequests` dipasang global lewat `HttpKernel::prependMiddleware` dari service provider. Cara ini sama di Laravel 10 (`app/Http/Kernel.php`) dan 11/12 (`bootstrap/app.php`), tanpa mengubah file aplikasi. Request yang tidak cocok dengan rute mana pun tetap tercatat dengan rute `(other)`. Middleware ini ditaruh paling depan, jadi durasinya juga mencakup middleware lain.
- Pencatatan terjadi di `terminate()`, setelah respons terkirim. Di PHP-FPM, Laravel memanggil `fastcgi_finish_request()` lebih dulu, jadi klien tidak ikut menunggu.
- Query diambil dari event `QueryExecuted`. Yang disimpan hanya teks SQL dengan placeholder `?`, tanpa nilai binding. `rows_returned` dan `rows_affected` selalu `null` karena Laravel tidak menyediakannya. Query yang sama persis berulang dalam satu request ditandai `repeated`, karena itu kemungkinan N+1.
- Peringatan diambil dari event `MessageLogged`. `warning` menjadi `WARN`, sedangkan `error`, `critical`, `alert`, dan `emergency` menjadi `ERROR`. `target` berisi kelas exception bila log membawa `context['exception']`, selain itu nama channel log bawaan. Exception yang dilaporkan handler sudah tercatat lewat log ini, jadi tidak muncul dua kali.
- PHP-FPM tidak berbagi memori antar-request, jadi catatan dan penghitung disimpan di store cache Laravel. Penghitung memakai `increment`, daftar per rute ditulis di bawah `Cache::lock`. Bila gembok tidak didapat dalam 1 detik, catatan request itu dilewati. Semua error telemetri ditelan dan tidak pernah menggagalkan request.

Batas dan penyensoran sama dengan `opskit-axum`:

- 25 request per `METHOD rute`, 200 query per request (sisanya dihitung di `queries_dropped`), dan 50 peringatan per request.
- SQL dipotong di 4000 byte, pesan di 1000 byte, header dan query string di 500 byte.
- Nilai header `authorization`, `cookie`, `set-cookie`, `proxy-authorization`, dan `x-api-key` menjadi `[disensor]`.
- Parameter query yang namanya mengandung `token`, `code`, `secret`, `password`, `key`, `state`, atau `signature` menjadi `nama=[disensor]`.

### Store cache

| Store | Catatan |
|---|---|
| `redis` | Disarankan. `increment` dan gembok atomik, bisa dipakai bersama beberapa server aplikasi (metriknya tergabung). |
| `memcached`, `database` | Berfungsi. Tiap request menambah beberapa operasi ke store itu. |
| `file` | Cukup untuk satu server. `increment` di store ini tidak atomik, jadi hitungan bisa sedikit meleset saat ramai. |
| `array` | Tidak menyimpan apa pun di antara request. Hanya untuk tes. |

Bila cache di-flush (`php artisan cache:clear`) atau kuncinya tergusur, penghitung kembali ke nol. opskit menganggapnya seperti proses yang restart.

## Keamanan

Endpoint ini memperlihatkan teks SQL, path, dan header. Penjagaannya berlapis:

1. Mati secara bawaan (`OPSKIT_ENABLED=false`).
2. Hanya peer TCP di `allowed_ips` yang dilayani (bawaan `127.0.0.1` dan `::1`, boleh CIDR). Alamatnya dibaca langsung dari `REMOTE_ADDR`, bukan `$request->ip()`, sehingga `TrustProxies` dan `X-Forwarded-For` tidak berpengaruh.
3. Request yang membawa `X-Forwarded-For`, `Forwarded`, `X-Real-IP`, `X-Forwarded-Host`, atau `X-Forwarded-Proto` selalu ditolak. Di belakang reverse proxy lokal (`proxy_pass` ke Octane atau `artisan serve`), `REMOTE_ADDR` adalah loopback juga untuk lalu lintas publik. Header proxy itulah tanda request datang dari luar.

Semua penolakan menjawab 404, jadi keberadaan endpoint tidak terlihat.

Lapisan 3 bergantung pada proxy yang memang mengirim header tersebut. Proxy yang tidak mengirimnya, atau modul `realip` nginx yang mengubah `$remote_addr`, bisa membuat request publik terlihat seperti lokal. Karena itu, sajikan endpoint opskit dari **vhost atau port internal tersendiri**, dan tolak path itu di vhost publik:

```nginx
# vhost publik
location ~ ^/(metrics|requests)(/|$) { return 404; }

# vhost internal: hanya loopback, dibaca opskit (lokal atau lewat ssh -L)
server {
    listen 127.0.0.1:8081;
    root /var/www/app/public;
    location ~ ^/(metrics|requests)(/|$) {
        include fastcgi_params;
        fastcgi_param SCRIPT_FILENAME $document_root/index.php;
        fastcgi_pass unix:/run/php/php8.3-fpm.sock;
    }
    location / { return 404; }
}
```

Bila aplikasi sendiri punya rute `/metrics` atau `/requests`, pakai `OPSKIT_PATH` (mis. `/_opskit`) dan sesuaikan pola `location`-nya.

Dengan PHP-FPM lewat FastCGI, `REMOTE_ADDR` berisi alamat klien yang terhubung ke nginx. Untuk vhost internal di atas, nilainya selalu `127.0.0.1`.

## Batasan

- Hanya request HTTP yang tercatat. Job antrean dan perintah artisan tidak tercatat.
- Durasi diukur sampai respons selesai dibuat. Isi `StreamedResponse` yang dikirim setelahnya tidak ikut dihitung.
- `http_in_flight` tidak disediakan, karena di PHP-FPM tidak ada proses yang bisa menghitungnya dengan murah.
- Satu catatan request ditulis per request ke cache. Untuk aplikasi yang sangat ramai, matikan detail dengan `OPSKIT_REQUESTS=false` dan biarkan metriknya saja.

## Tes

```bash
composer install
vendor/bin/phpunit            # unit + feature (orchestra/testbench)
php tests/standalone.php      # tanpa Composer: Redact, Metrics, Capture, bentuk fixture
```

`OPSKIT_TEST_CACHE=file vendor/bin/phpunit` menjalankan tes yang sama dengan store `file`, untuk menguji jalur gembok dan `increment`. [tests/fixtures/requests.json](tests/fixtures/requests.json) adalah contoh jawaban `GET /requests` yang dibaca tes di sisi Rust.
