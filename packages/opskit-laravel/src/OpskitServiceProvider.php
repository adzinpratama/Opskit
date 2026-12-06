<?php

namespace Opskit\Laravel;

use Illuminate\Contracts\Http\Kernel as HttpKernel;
use Illuminate\Database\Events\QueryExecuted;
use Illuminate\Log\Events\MessageLogged;
use Illuminate\Support\ServiceProvider;
use Opskit\Laravel\Http\RecordRequests;
use Throwable;

/**
 * Didaftarkan otomatis lewat package discovery. Saat opskit.enabled mati, paket ini tidak
 * memasang apa pun selain konfigurasinya.
 */
final class OpskitServiceProvider extends ServiceProvider
{
    public function register(): void
    {
        $this->mergeConfigFrom(__DIR__.'/../config/opskit.php', 'opskit');

        $this->app->singleton(Capture::class);
        $this->app->singleton(Store::class, function ($app): Store {
            $config = $app['config'];

            return new Store(
                $app['cache']->store($config->get('opskit.cache_store')),
                (string) $config->get('opskit.cache_prefix', 'opskit:'),
                (int) $config->get('opskit.per_route', Store::DEFAULT_PER_ROUTE),
                (int) $config->get('opskit.record_ttl', 604_800),
            );
        });
    }

    public function boot(): void
    {
        if ($this->app->runningInConsole()) {
            $this->publishes([
                __DIR__.'/../config/opskit.php' => $this->app->configPath('opskit.php'),
            ], 'opskit-config');
        }

        if (! $this->app['config']->get('opskit.enabled', false)) {
            return;
        }

        $this->listen();
        $this->loadRoutesFrom(__DIR__.'/../routes/opskit.php');

        // Middleware global lewat HTTP Kernel: berlaku sama di Laravel 10 (app/Http/Kernel.php) dan
        // 11/12 (bootstrap/app.php), dan mencakup request yang tidak cocok dengan rute (404).
        // Ditaruh paling depan supaya durasinya mencakup middleware lain.
        $kernel = $this->app->make(HttpKernel::class);
        if (method_exists($kernel, 'prependMiddleware')) {
            $kernel->prependMiddleware(RecordRequests::class);
        }
    }

    private function listen(): void
    {
        $events = $this->app['events'];
        $capture = $this->app->make(Capture::class);

        $events->listen(QueryExecuted::class, function (QueryExecuted $e) use ($capture): void {
            try {
                // Hanya teks SQL dengan placeholder; nilai binding tidak pernah disimpan.
                $capture->addQuery($e->sql, (float) $e->time);
            } catch (Throwable) {
            }
        });

        $events->listen(MessageLogged::class, function (MessageLogged $e) use ($capture): void {
            try {
                if (! $capture->active()) {
                    return;
                }
                $exception = $e->context['exception'] ?? null;
                // Exception yang dilaporkan handler juga tercatat lewat log ini (level error), jadi
                // tidak perlu didengarkan terpisah. Target = kelas exception atau channel log.
                $target = $exception instanceof Throwable
                    ? get_class($exception)
                    : (string) ($this->app['config']->get('logging.default') ?? 'log');
                $capture->addLog((string) $e->level, $target, (string) $e->message);
            } catch (Throwable) {
            }
        });
    }
}
