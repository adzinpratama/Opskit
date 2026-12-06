<?php

namespace Opskit\Laravel;

use Illuminate\Contracts\Cache\LockProvider;
use Illuminate\Contracts\Cache\Repository;
use Throwable;

/**
 * Penyimpan catatan request dan penghitung metrik di store cache Laravel. PHP-FPM tidak berbagi
 * memori antar-request, jadi semua yang harus bertahan lewat cache (sebaiknya redis).
 *
 * Kunci (di bawah awalan config opskit.cache_prefix):
 * - seq                  nomor urut catatan terakhir (increment)
 * - rec:{seq}            satu catatan request (dengan TTL)
 * - routes               indeks kunci "METHOD rute" yang pernah tercatat
 * - route:{sha1}         daftar seq terbaru untuk satu kunci rute (paling lama dulu)
 * - series               indeks kombinasi label metrik [method, route, status]
 * - m:{sha1}:b{i}        jumlah pengamatan di bucket ke-i (tidak kumulatif)
 * - m:{sha1}:sum_us      jumlah durasi dalam mikrodetik
 * - known:{sha1}         penanda bahwa anggota sudah masuk indeks (agar indeks tidak dibaca tiap request)
 *
 * Semua metode publik menelan error cache: telemetri tidak boleh menggagalkan aplikasi.
 */
final class Store
{
    /** Batas jumlah request per jawaban GET /requests. */
    public const MAX_LIMIT = 200;

    public const DEFAULT_PER_ROUTE = 25;

    /** Lama kunci gembok dipegang paling lama (detik). */
    private const LOCK_SECONDS = 5;

    /** Lama menunggu gembok sebelum menyerah (detik); catatan request itu dilewati. */
    private const LOCK_WAIT_SECONDS = 1;

    /** TTL "selamanya" untuk penanda indeks, supaya Repository::add memakai add atomik store. */
    private const MARKER_TTL = 315_360_000;

    private int $perRoute;

    public function __construct(
        private Repository $cache,
        private string $prefix = 'opskit:',
        int $perRoute = self::DEFAULT_PER_ROUTE,
        private int $recordTtl = 604_800,
    ) {
        $this->perRoute = max(1, $perRoute);
    }

    /**
     * Menyimpan satu catatan (tanpa seq; seq diberikan di sini) di daftar rutenya, membuang yang
     * paling lama bila melewati batas per rute.
     *
     * @param  array<string, mixed>  $record
     */
    public function record(array $record): void
    {
        try {
            $seq = $this->increment('seq');
            if ($seq === null) {
                return;
            }
            $record = ['seq' => $seq] + $record;
            $routeKey = $record['method'].' '.$record['route'];
            $listKey = 'route:'.sha1($routeKey);

            $this->locked($listKey, function () use ($seq, $record, $listKey): void {
                $this->cache->put($this->key('rec:'.$seq), $record, $this->recordTtl);
                $list = $this->cache->get($this->key($listKey));
                $list = is_array($list) ? $list : [];
                $list[] = $seq;
                while (count($list) > $this->perRoute) {
                    $old = array_shift($list);
                    $this->cache->forget($this->key('rec:'.$old));
                }
                $this->cache->forever($this->key($listKey), $list);
            });
            $this->addToIndex('routes', $routeKey);
        } catch (Throwable) {
            // Telemetri tidak boleh menggagalkan request.
        }
    }

    /**
     * Request terbaru (paling baru dulu), opsional untuk satu rute ("GET /items/{id}" atau hanya
     * pola rutenya).
     *
     * @return list<array<string, mixed>>
     */
    public function recent(?string $route, int $limit): array
    {
        $limit = max(0, min($limit, self::MAX_LIMIT));
        if ($limit === 0) {
            return [];
        }
        try {
            $seqs = [];
            foreach ($this->index('routes') as $routeKey) {
                $path = explode(' ', $routeKey, 2)[1] ?? '';
                if ($route !== null && $route !== $routeKey && $route !== $path) {
                    continue;
                }
                $list = $this->cache->get($this->key('route:'.sha1($routeKey)));
                foreach (is_array($list) ? $list : [] as $seq) {
                    $seqs[] = (int) $seq;
                }
            }
            rsort($seqs);
            $out = [];
            // Catatan yang kedaluwarsa dilewati, jadi ambil bertahap sampai cukup.
            foreach (array_chunk($seqs, $limit) as $chunk) {
                $keys = array_map(fn (int $s): string => $this->key('rec:'.$s), $chunk);
                foreach ($this->cache->many($keys) as $rec) {
                    if (is_array($rec)) {
                        $out[] = $rec;
                        if (count($out) === $limit) {
                            return $out;
                        }
                    }
                }
            }

            return $out;
        } catch (Throwable) {
            return [];
        }
    }

    /**
     * @return array<string, mixed>|null
     */
    public function get(int $seq): ?array
    {
        try {
            $rec = $this->cache->get($this->key('rec:'.$seq));

            return is_array($rec) ? $rec : null;
        } catch (Throwable) {
            return null;
        }
    }

    /**
     * Menambah satu pengamatan ke counter dan histogram HTTP.
     */
    public function observe(string $method, string $route, int $status, float $seconds): void
    {
        try {
            $member = json_encode([$method, $route, $status], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_INVALID_UTF8_SUBSTITUTE);
            if ($member === false) {
                return;
            }
            $id = 'm:'.sha1($member);
            $this->increment($id.':b'.Metrics::bucketIndex($seconds));
            $this->increment($id.':sum_us', (int) round(max(0.0, $seconds) * 1_000_000));
            $this->addToIndex('series', $member);
        } catch (Throwable) {
            // Telemetri tidak boleh menggagalkan request.
        }
    }

    /**
     * Semua deret metrik HTTP untuk Metrics::render.
     *
     * @return list<array{method: string, route: string, status: int, buckets: list<int>, sum: float}>
     */
    public function series(): array
    {
        try {
            $out = [];
            $slots = count(Metrics::BUCKETS) + 1;
            foreach ($this->index('series') as $member) {
                $labels = json_decode($member, true);
                if (! is_array($labels) || count($labels) !== 3) {
                    continue;
                }
                $id = 'm:'.sha1($member);
                $keys = [];
                for ($i = 0; $i < $slots; $i++) {
                    $keys[] = $this->key($id.':b'.$i);
                }
                $keys[] = $this->key($id.':sum_us');
                $values = array_values($this->cache->many($keys));
                $buckets = [];
                for ($i = 0; $i < $slots; $i++) {
                    $buckets[] = (int) ($values[$i] ?? 0);
                }
                $out[] = [
                    'method' => (string) $labels[0],
                    'route' => (string) $labels[1],
                    'status' => (int) $labels[2],
                    'buckets' => $buckets,
                    'sum' => ((int) ($values[$slots] ?? 0)) / 1_000_000,
                ];
            }
            usort($out, fn (array $a, array $b): int => [$a['route'], $a['method'], $a['status']] <=> [$b['route'], $b['method'], $b['status']]);

            return $out;
        } catch (Throwable) {
            return [];
        }
    }

    private function key(string $name): string
    {
        return $this->prefix.$name;
    }

    /**
     * Increment yang juga bekerja di store yang menolak increment kunci kosong (database,
     * memcached).
     */
    private function increment(string $name, int $by = 1): ?int
    {
        $key = $this->key($name);
        $value = $this->cache->increment($key, $by);
        if ($value === false || $value === null) {
            $this->cache->add($key, 0, self::MARKER_TTL);
            $value = $this->cache->increment($key, $by);
        }

        return is_numeric($value) ? (int) $value : null;
    }

    /**
     * @return list<string>
     */
    private function index(string $name): array
    {
        $list = $this->cache->get($this->key($name));

        return is_array($list) ? array_values(array_filter($list, 'is_string')) : [];
    }

    /**
     * Menambah anggota ke indeks. Penanda per anggota membuat jalur biasa hanya satu operasi add;
     * gembok hanya diambil sekali saat anggota baru.
     */
    private function addToIndex(string $name, string $member): void
    {
        $marker = $this->key('known:'.sha1($name."\0".$member));
        if (! $this->cache->add($marker, 1, self::MARKER_TTL)) {
            return;
        }
        $ok = $this->locked($name, function () use ($name, $member): void {
            $list = $this->index($name);
            if (! in_array($member, $list, true)) {
                $list[] = $member;
                $this->cache->forever($this->key($name), $list);
            }
        });
        if (! $ok) {
            // Dicoba lagi pada request berikutnya.
            $this->cache->forget($marker);
        }
    }

    /**
     * Menjalankan $fn di bawah gembok cache bila store mendukungnya. Tidak pernah melempar karena
     * gembok: mengembalikan false bila gembok tidak didapat.
     */
    private function locked(string $name, callable $fn): bool
    {
        $store = $this->cache->getStore();
        if (! $store instanceof LockProvider) {
            $fn();

            return true;
        }
        $lock = $store->lock($this->key('lock:'.$name), self::LOCK_SECONDS);
        try {
            if (! $lock->block(self::LOCK_WAIT_SECONDS)) {
                return false;
            }
        } catch (Throwable) {
            return false;
        }
        try {
            $fn();
        } finally {
            $lock->release();
        }

        return true;
    }
}
