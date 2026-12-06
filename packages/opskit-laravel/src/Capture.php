<?php

namespace Opskit\Laravel;

/**
 * Penampung query SQL dan log WARN/ERROR selama satu request. Satu instans per proses (singleton),
 * dibuka di awal request oleh RecordRequests dan dikosongkan saat request selesai, jadi juga aman
 * untuk Octane yang melayani banyak request berurutan dalam satu proses.
 */
final class Capture
{
    /** Query per request yang disimpan; sisanya hanya dihitung. */
    public const MAX_QUERIES = 200;

    /** Peringatan/error per request yang disimpan. */
    public const MAX_EVENTS = 50;

    /** Panjang teks SQL yang disimpan. */
    public const MAX_SQL = 4000;

    public const MAX_MESSAGE = 1000;

    private bool $active = false;

    /** @var list<array{0: string, 1: float}> */
    private array $queries = [];

    private int $dropped = 0;

    /** @var list<array{level: string, target: string, message: string}> */
    private array $events = [];

    public function begin(): void
    {
        $this->reset();
        $this->active = true;
    }

    public function active(): bool
    {
        return $this->active;
    }

    public function addQuery(string $sql, float $durationMs): void
    {
        if (! $this->active) {
            return;
        }
        if (count($this->queries) >= self::MAX_QUERIES) {
            $this->dropped++;

            return;
        }
        $this->queries[] = [Redact::clip(trim($sql), self::MAX_SQL), $durationMs];
    }

    /**
     * Mencatat satu baris log bila levelnya warning atau lebih berat.
     */
    public function addLog(string $level, string $target, string $message): void
    {
        $mapped = self::level($level);
        if (! $this->active || $mapped === null || count($this->events) >= self::MAX_EVENTS) {
            return;
        }
        $this->events[] = [
            'level' => $mapped,
            'target' => $target,
            'message' => Redact::clip($message, self::MAX_MESSAGE),
        ];
    }

    /**
     * Level PSR-3 ke level opskit: warning menjadi WARN, error ke atas menjadi ERROR, sisanya
     * tidak dicatat.
     */
    public static function level(string $level): ?string
    {
        return match (strtolower($level)) {
            'warning' => 'WARN',
            'error', 'critical', 'alert', 'emergency' => 'ERROR',
            default => null,
        };
    }

    /**
     * Menutup penampung dan mengembalikan isinya, dengan jumlah pengulangan tiap teks SQL.
     *
     * @return array{queries: list<array<string, mixed>>, queries_dropped: int, db_ms: float, events: list<array<string, string>>}
     */
    public function finish(): array
    {
        $counts = [];
        foreach ($this->queries as [$sql]) {
            $counts[$sql] = ($counts[$sql] ?? 0) + 1;
        }
        $queries = [];
        $dbMs = 0.0;
        foreach ($this->queries as [$sql, $ms]) {
            $dbMs += $ms;
            $queries[] = [
                'sql' => $sql,
                'duration_ms' => $ms,
                // Laravel tidak memberi jumlah baris lewat QueryExecuted.
                'rows_returned' => null,
                'rows_affected' => null,
                'repeated' => $counts[$sql],
            ];
        }
        $out = [
            'queries' => $queries,
            'queries_dropped' => $this->dropped,
            'db_ms' => $dbMs,
            'events' => $this->events,
        ];
        $this->reset();

        return $out;
    }

    public function reset(): void
    {
        $this->active = false;
        $this->queries = [];
        $this->dropped = 0;
        $this->events = [];
    }
}
