<?php

namespace Opskit\Laravel\Http\Controllers;

use Illuminate\Contracts\Config\Repository as Config;
use Opskit\Laravel\Metrics;
use Opskit\Laravel\Store;
use Symfony\Component\HttpFoundation\Response;

/**
 * GET /metrics: metrik HTTP dalam format OpenMetrics.
 */
final class MetricsController
{
    public function __invoke(Store $store, Config $config): Response
    {
        $body = Metrics::render((string) $config->get('opskit.prefix', 'laravel'), $store->series());

        return new Response($body, Response::HTTP_OK, [
            'Content-Type' => Metrics::CONTENT_TYPE,
            'Cache-Control' => 'no-store',
        ]);
    }
}
