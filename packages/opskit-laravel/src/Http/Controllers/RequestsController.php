<?php

namespace Opskit\Laravel\Http\Controllers;

use Illuminate\Contracts\Config\Repository as Config;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\Request;
use Opskit\Laravel\Store;
use Symfony\Component\HttpFoundation\Response;

/**
 * GET /requests[?route=…&limit=…] dan GET /requests/{seq}: catatan request terbaru, bentuknya sama
 * dengan RequestRecord di opskit-core.
 */
final class RequestsController
{
    private const JSON_FLAGS = JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE
        | JSON_INVALID_UTF8_SUBSTITUTE | JSON_PRESERVE_ZERO_FRACTION;

    public function __construct(private Store $store, private Config $config) {}

    public function index(Request $request): Response
    {
        if (! $this->config->get('opskit.requests', true)) {
            return $this->disabled();
        }
        $route = $request->query('route');
        $limit = $request->query('limit');
        $limit = is_string($limit) && ctype_digit($limit)
            ? (int) $limit
            : Store::DEFAULT_PER_ROUTE;

        return new JsonResponse(
            $this->store->recent(is_string($route) && $route !== '' ? $route : null, $limit),
            Response::HTTP_OK, ['Cache-Control' => 'no-store'], self::JSON_FLAGS,
        );
    }

    public function show(string $seq): Response
    {
        if (! $this->config->get('opskit.requests', true)) {
            return $this->disabled();
        }
        $record = ctype_digit($seq) ? $this->store->get((int) $seq) : null;
        if ($record === null) {
            return new Response('', Response::HTTP_NOT_FOUND);
        }

        return new JsonResponse($record, Response::HTTP_OK, ['Cache-Control' => 'no-store'], self::JSON_FLAGS);
    }

    private function disabled(): Response
    {
        return new Response('catatan request tidak aktif (opskit.requests)', Response::HTTP_NOT_FOUND);
    }
}
