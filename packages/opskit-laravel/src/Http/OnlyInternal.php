<?php

namespace Opskit\Laravel\Http;

use Closure;
use Illuminate\Contracts\Config\Repository as Config;
use Illuminate\Http\Request;
use Symfony\Component\HttpFoundation\IpUtils;
use Symfony\Component\HttpFoundation\Response;

/**
 * Hanya peer TCP di opskit.allowed_ips yang boleh membaca endpoint opskit. Selain itu 404, supaya
 * keberadaan endpoint tidak terlihat.
 *
 * Alamat diambil dari REMOTE_ADDR, bukan $request->ip(): ip() bisa mengikuti X-Forwarded-For bila
 * TrustProxies dipasang. Request yang membawa header proxy ditolak, karena di belakang reverse
 * proxy lokal REMOTE_ADDR selalu loopback, juga untuk lalu lintas publik.
 */
final class OnlyInternal
{
    /** Header yang menandakan request diteruskan proxy. */
    public const PROXY_HEADERS = ['x-forwarded-for', 'forwarded', 'x-real-ip', 'x-forwarded-host', 'x-forwarded-proto'];

    public function __construct(private Config $config) {}

    public function handle(Request $request, Closure $next): mixed
    {
        if (! $this->allowed($request)) {
            return new Response('', Response::HTTP_NOT_FOUND);
        }

        return $next($request);
    }

    private function allowed(Request $request): bool
    {
        foreach (self::PROXY_HEADERS as $header) {
            if ($request->headers->has($header)) {
                return false;
            }
        }
        $peer = $request->server('REMOTE_ADDR');
        $allowed = $this->config->get('opskit.allowed_ips', []);
        if (! is_string($peer) || $peer === '' || ! is_array($allowed) || $allowed === []) {
            return false;
        }

        return IpUtils::checkIp($peer, array_values(array_filter($allowed, 'is_string')));
    }
}
