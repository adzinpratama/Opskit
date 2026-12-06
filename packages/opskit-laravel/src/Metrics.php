<?php

namespace Opskit\Laravel;

/**
 * Render metrik HTTP dalam format teks OpenMetrics 1.0, dengan nama dan bucket yang sama dengan
 * opskit-axum.
 */
final class Metrics
{
    public const CONTENT_TYPE = 'application/openmetrics-text; version=1.0.0; charset=utf-8';

    /** Batas bucket latensi (detik): 5 ms sampai 60 detik. */
    public const BUCKETS = [0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 20.0, 40.0, 60.0];

    /**
     * Satu deret per kombinasi label. "buckets" berisi jumlah pengamatan per bucket (tidak
     * kumulatif), sepanjang count(BUCKETS) + 1 dengan elemen terakhir untuk +Inf; "sum" dalam detik.
     *
     * @param  list<array{method: string, route: string, status: int|string, buckets: list<int>, sum: float}>  $series
     */
    public static function render(string $prefix, array $series): string
    {
        $prefix = self::name($prefix);
        $requests = $prefix.'_http_requests';
        $duration = $prefix.'_http_request_duration_seconds';

        $counter = "# HELP {$requests} Request HTTP per rute dan status.\n# TYPE {$requests} counter\n";
        $histogram = "# HELP {$duration} Lama request HTTP per rute sampai respons selesai dibuat.\n"
            ."# TYPE {$duration} histogram\n";

        foreach ($series as $s) {
            $labels = 'method="'.self::escape($s['method']).'",route="'.self::escape($s['route'])
                .'",status="'.self::escape((string) $s['status']).'"';
            $total = 0;
            foreach (self::BUCKETS as $i => $le) {
                $total += (int) ($s['buckets'][$i] ?? 0);
                $histogram .= "{$duration}_bucket{{$labels},le=\"".self::number($le)."\"} {$total}\n";
            }
            $total += (int) ($s['buckets'][count(self::BUCKETS)] ?? 0);
            $histogram .= "{$duration}_bucket{{$labels},le=\"+Inf\"} {$total}\n";
            $histogram .= "{$duration}_sum{{$labels}} ".self::number((float) $s['sum'])."\n";
            $histogram .= "{$duration}_count{{$labels}} {$total}\n";
            $counter .= "{$requests}_total{{$labels}} {$total}\n";
        }

        return $counter.$histogram."# EOF\n";
    }

    /**
     * Indeks bucket untuk satu pengamatan (count(BUCKETS) untuk +Inf).
     */
    public static function bucketIndex(float $seconds): int
    {
        foreach (self::BUCKETS as $i => $le) {
            if ($seconds <= $le) {
                return $i;
            }
        }

        return count(self::BUCKETS);
    }

    /** Nama metrik yang sah: karakter lain diganti "_". */
    public static function name(string $prefix): string
    {
        $name = preg_replace('/[^a-zA-Z0-9_:]/', '_', $prefix) ?? 'laravel';
        if ($name === '' || ctype_digit($name[0])) {
            $name = '_'.$name;
        }

        return $name;
    }

    public static function escape(string $value): string
    {
        return str_replace(['\\', '"', "\n"], ['\\\\', '\\"', '\\n'], $value);
    }

    /** Angka desimal seperti prometheus-client: 1 menjadi "1.0", 0.005 tetap "0.005". */
    public static function number(float $value): string
    {
        if (is_nan($value)) {
            return 'NaN';
        }
        if (is_infinite($value)) {
            return $value > 0 ? '+Inf' : '-Inf';
        }
        // Tanpa notasi eksponen dan tidak bergantung pada serialize_precision.
        $text = rtrim(rtrim(sprintf('%.12F', $value), '0'), '.');
        if ($text === '-0') {
            $text = '0';
        }

        return str_contains($text, '.') ? $text : $text.'.0';
    }
}
