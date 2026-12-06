<?php

namespace Opskit\Laravel\Http;

use Closure;
use Illuminate\Contracts\Config\Repository as Config;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\Log;
use Illuminate\Support\Str;
use Opskit\Laravel\Capture;
use Opskit\Laravel\Redact;
use Opskit\Laravel\Store;
use Symfony\Component\HttpFoundation\Response;
use Throwable;

/**
 * Middleware global yang mengukur setiap request. Kerja berat (menulis ke cache) dilakukan di
 * terminate(), setelah respons terkirim ke klien.
 */
final class RecordRequests
{
    public const HEADER = 'X-Request-Id';

    /** Label rute untuk request yang tidak cocok dengan rute mana pun. */
    public const UNMATCHED_ROUTE = '(other)';

    /** Awalan nama rute milik paket ini; rute itu tidak dicatat. */
    public const OWN_ROUTE_PREFIX = 'opskit.';

    private const ATTR = 'opskit';

    /** Bentuk request id dari klien yang diterima; selain itu dibuatkan UUID baru. */
    private const REQUEST_ID_PATTERN = '/^[A-Za-z0-9._:\-]{1,128}$/';

    public function __construct(
        private Capture $capture,
        private Store $store,
        private Config $config,
    ) {}

    public function handle(Request $request, Closure $next): mixed
    {
        $incoming = $request->headers->get(self::HEADER);
        $id = is_string($incoming) && preg_match(self::REQUEST_ID_PATTERN, $incoming) === 1
            ? $incoming
            : (string) Str::uuid();
        $request->headers->set(self::HEADER, $id);
        $request->attributes->set(self::ATTR, [
            'id' => $id,
            'started_ms' => (int) floor(microtime(true) * 1000),
            'started_ns' => hrtime(true),
        ]);
        try {
            $this->capture->begin();
            self::shareLogContext($id);
        } catch (Throwable) {
        }

        $response = $next($request);

        try {
            $state = $request->attributes->get(self::ATTR);
            if (is_array($state)) {
                $state['duration_ns'] = hrtime(true) - $state['started_ns'];
                $request->attributes->set(self::ATTR, $state);
            }
            if ($response instanceof Response && ! $response->headers->has(self::HEADER)) {
                $response->headers->set(self::HEADER, $id);
            }
        } catch (Throwable) {
        }

        return $response;
    }

    public function terminate(Request $request, mixed $response): void
    {
        try {
            $this->recordRequest($request, $response);
        } catch (Throwable) {
            // Telemetri tidak boleh menggagalkan request.
        } finally {
            $this->capture->reset();
        }
    }

    private function recordRequest(Request $request, mixed $response): void
    {
        $state = $request->attributes->get(self::ATTR);
        if (! is_array($state) || ! $response instanceof Response) {
            return;
        }
        $captured = $this->capture->finish();

        $route = $request->route();
        $name = is_object($route) && method_exists($route, 'getName') ? $route->getName() : null;
        if (is_string($name) && str_starts_with($name, self::OWN_ROUTE_PREFIX)) {
            return;
        }
        $pattern = is_object($route) && method_exists($route, 'uri')
            ? '/'.ltrim((string) $route->uri(), '/')
            : self::UNMATCHED_ROUTE;

        $method = $request->getMethod();
        $status = $response->getStatusCode();
        $durationNs = $state['duration_ns'] ?? (hrtime(true) - $state['started_ns']);
        $seconds = $durationNs / 1e9;

        $this->store->observe($method, $pattern, $status, $seconds);

        if (! $this->config->get('opskit.requests', true)) {
            return;
        }
        $query = $request->server('QUERY_STRING');
        $referer = $request->headers->get('referer');

        $this->store->record([
            'request_id' => $response->headers->get(self::HEADER) ?? $state['id'],
            'method' => $method,
            'route' => $pattern,
            'path' => $request->getPathInfo(),
            'query' => is_string($query) && $query !== '' ? Redact::query($query) : null,
            'page' => Redact::refererPath(is_string($referer) ? $referer : null),
            'status' => $status,
            'request_headers' => Redact::headers($request->headers->all()),
            'response_headers' => Redact::headers($response->headers->all()),
            'started_ms' => $state['started_ms'],
            'duration_ms' => $durationNs / 1e6,
            'queries' => $captured['queries'],
            'queries_dropped' => $captured['queries_dropped'],
            'db_ms' => $captured['db_ms'],
            'events' => $captured['events'],
        ]);
    }

    /**
     * Menyertakan request_id di setiap baris log request ini. shareContext juga berlaku untuk
     * channel yang dibuat belakangan; withContext hanya untuk channel bawaan.
     */
    private static function shareLogContext(string $id): void
    {
        $logger = Log::getFacadeRoot();
        if (is_object($logger) && method_exists($logger, 'shareContext')) {
            $logger->shareContext(['request_id' => $id]);
        } elseif (is_object($logger)) {
            Log::withContext(['request_id' => $id]);
        }
    }
}
