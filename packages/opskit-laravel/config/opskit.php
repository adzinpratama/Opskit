<?php

return [

    /*
    | Mengaktifkan pencatatan dan endpoint /metrics serta /requests. Mati secara bawaan: endpoint ini
    | memperlihatkan teks SQL dan header request, jadi nyalakan hanya bila aksesnya sudah dibatasi.
    */
    'enabled' => (bool) env('OPSKIT_ENABLED', false),

    /*
    | Menyimpan detail request (query SQL, peringatan, header) untuk GET /requests. Bila dimatikan,
    | hanya metrik yang dicatat dan /requests menjawab 404.
    */
    'requests' => (bool) env('OPSKIT_REQUESTS', true),

    /*
    | Awalan nama metrik: laravel_http_requests_total, laravel_http_request_duration_seconds.
    */
    'prefix' => env('OPSKIT_METRICS_PREFIX', 'laravel'),

    /*
    | Awalan path endpoint. Bawaan kosong: /metrics dan /requests. opskit menurunkan alamat
    | /requests dari metrics_url dengan mengganti akhiran /metrics, jadi keduanya harus sejajar.
    */
    'path' => env('OPSKIT_PATH', ''),

    /*
    | Alamat TCP peer (REMOTE_ADDR) yang boleh membaca endpoint; boleh CIDR. Header X-Forwarded-For
    | tidak pernah dipercaya, dan request yang membawa header proxy selalu ditolak (404).
    */
    'allowed_ips' => array_values(array_filter(array_map(
        'trim',
        explode(',', (string) env('OPSKIT_ALLOWED_IPS', '127.0.0.1,::1'))
    ))),

    /*
    | Store cache untuk catatan dan penghitung (null = store bawaan aplikasi). PHP-FPM tidak berbagi
    | memori antar-request, jadi semua data lewat cache. Pakai redis di produksi; store array tidak
    | menyimpan apa pun di antara request.
    */
    'cache_store' => env('OPSKIT_CACHE_STORE'),

    /*
    | Awalan kunci cache milik opskit.
    */
    'cache_prefix' => env('OPSKIT_CACHE_PREFIX', 'opskit:'),

    /*
    | Jumlah request terbaru yang disimpan per "METHOD rute".
    */
    'per_route' => (int) env('OPSKIT_PER_ROUTE', 25),

    /*
    | Umur maksimum satu catatan request di cache (detik).
    */
    'record_ttl' => (int) env('OPSKIT_RECORD_TTL', 604800),

];
