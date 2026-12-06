<?php

namespace Opskit\Laravel;

/**
 * Penyensoran dan pemotongan teks sebelum disimpan, sama dengan opskit-axum (requests.rs).
 */
final class Redact
{
    /** Pengganti nilai yang disensor. */
    public const REDACTED = '[disensor]';

    /** Panjang nilai header dan query string yang disimpan (byte). */
    public const MAX_HEADER = 500;

    /** Header yang nilainya tidak pernah disimpan. */
    public const HEADERS = ['authorization', 'cookie', 'set-cookie', 'proxy-authorization', 'x-api-key'];

    /** Bagian nama parameter query yang nilainya disensor (token OAuth, sandi, kunci). */
    public const PARAMS = ['token', 'code', 'secret', 'password', 'key', 'state', 'signature'];

    /**
     * Header sebagai pasangan [nama, nilai] (satu pasangan per nilai), kredensial disensor, nilai
     * panjang dipotong.
     *
     * @param  array<string, list<string|null>|string|null>  $headers  bentuk HeaderBag::all()
     * @return list<array{0: string, 1: string}>
     */
    public static function headers(array $headers): array
    {
        $out = [];
        foreach ($headers as $name => $values) {
            $name = strtolower((string) $name);
            foreach ((array) $values as $value) {
                $out[] = [
                    $name,
                    in_array($name, self::HEADERS, true)
                        ? self::REDACTED
                        : self::clip((string) $value, self::MAX_HEADER),
                ];
            }
        }

        return $out;
    }

    /**
     * Query string (tanpa "?") dengan nilai parameter sensitif disensor.
     */
    public static function query(string $query): string
    {
        $parts = [];
        foreach (explode('&', $query) as $pair) {
            $eq = strpos($pair, '=');
            if ($eq !== false) {
                $name = substr($pair, 0, $eq);
                $lower = strtolower($name);
                foreach (self::PARAMS as $p) {
                    if (str_contains($lower, $p)) {
                        $pair = $name.'='.self::REDACTED;
                        break;
                    }
                }
            }
            $parts[] = $pair;
        }

        return self::clip(implode('&', $parts), self::MAX_HEADER);
    }

    /**
     * Path halaman dari nilai Referer: "https://host/sesi/1?x#y" menjadi "/sesi/1".
     */
    public static function refererPath(?string $referer): ?string
    {
        if ($referer === null || $referer === '') {
            return null;
        }
        $scheme = strpos($referer, '://');
        if ($scheme !== false) {
            $after = substr($referer, $scheme + 3);
            $slash = strpos($after, '/');
            if ($slash === false) {
                return null;
            }
            $rest = substr($after, $slash);
        } elseif (str_starts_with($referer, '/')) {
            $rest = $referer;
        } else {
            return null;
        }
        $path = preg_split('/[?#]/', $rest, 2)[0] ?? '';

        return self::clip($path === '' ? '/' : $path, self::MAX_HEADER);
    }

    /**
     * Memotong teks sampai $max byte tanpa memecah karakter UTF-8, ditambah "…" bila terpotong.
     */
    public static function clip(string $s, int $max): string
    {
        if (strlen($s) <= $max) {
            return $s;
        }
        $cut = function_exists('mb_strcut') ? mb_strcut($s, 0, $max, 'UTF-8') : substr($s, 0, $max);

        return $cut.'…';
    }
}
