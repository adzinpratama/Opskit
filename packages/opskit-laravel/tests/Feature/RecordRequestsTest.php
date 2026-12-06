<?php

namespace Opskit\Laravel\Tests\Feature;

use Illuminate\Database\Connection;
use Illuminate\Database\Events\QueryExecuted;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Log;
use Opskit\Laravel\Metrics;
use Opskit\Laravel\Tests\TestCase;

final class RecordRequestsTest extends TestCase
{
    private const SQL = 'select 1 as n';

    protected function defineRoutes($router): void
    {
        $router->get('/users/{user}', function (string $user) {
            if (extension_loaded('pdo_sqlite')) {
                DB::select(self::SQL);
                DB::select(self::SQL);
            } else {
                // Tanpa driver sqlite: event yang sama dengan yang dikirim Connection setelah query.
                $connection = new Connection(fn () => null);
                event(new QueryExecuted(self::SQL, [], 1.5, $connection));
                event(new QueryExecuted(self::SQL, [], 2.5, $connection));
            }
            Log::warning('pengguna lambat dimuat');
            Log::info('tidak dicatat');

            return 'user '.$user;
        });
    }

    public function test_records_request_with_queries_events_and_redaction(): void
    {
        $res = $this->withHeaders([
            'Referer' => 'http://h/sesi/1?x#y',
            'Cookie' => 'sid=rahasia',
            'X-Request-Id' => 'req-123',
        ])->get('/users/5?token=abc&page=2');
        $res->assertOk();
        $res->assertHeader('X-Request-Id', 'req-123');
        $this->flushHeaders();

        $list = $this->get('/requests')->assertOk()->json();
        $this->assertCount(1, $list, 'endpoint opskit sendiri tidak ikut tercatat');
        $r = $list[0];

        $this->assertIsInt($r['seq']);
        $this->assertSame('req-123', $r['request_id']);
        $this->assertSame('GET', $r['method']);
        $this->assertSame('/users/{user}', $r['route']);
        $this->assertSame('/users/5', $r['path']);
        $this->assertSame('token=[disensor]&page=2', $r['query']);
        $this->assertSame('/sesi/1', $r['page']);
        $this->assertSame(200, $r['status']);
        $this->assertContains(['cookie', '[disensor]'], $r['request_headers']);
        $this->assertContains(['x-request-id', 'req-123'], $r['response_headers']);
        $this->assertIsInt($r['started_ms']);
        $this->assertIsFloat($r['duration_ms']);

        $this->assertCount(2, $r['queries']);
        foreach ($r['queries'] as $q) {
            $this->assertSame(self::SQL, $q['sql']);
            $this->assertSame(2, $q['repeated']);
            $this->assertArrayHasKey('rows_returned', $q);
            $this->assertArrayHasKey('rows_affected', $q);
        }
        $this->assertSame(0, $r['queries_dropped']);
        $this->assertIsFloat($r['db_ms']);
        $this->assertSame([['level' => 'WARN', 'target' => 'null', 'message' => 'pengguna lambat dimuat']], $r['events']);

        $this->assertCount(1, $this->get('/requests?route=/users/{user}')->json());
        $this->assertCount(1, $this->get('/requests?route='.urlencode('GET /users/{user}'))->json());
        $this->assertCount(0, $this->get('/requests?route=/lain')->json());
        $this->get('/requests/'.$r['seq'])->assertOk()->assertJsonPath('route', '/users/{user}');
        $this->get('/requests/999999')->assertNotFound();
    }

    public function test_generates_request_id_when_missing_or_malformed(): void
    {
        $id = $this->withHeaders(['X-Request-Id' => "bad id\n"])->get('/users/1')->headers->get('X-Request-Id');
        $this->assertMatchesRegularExpression('/^[0-9a-f-]{36}$/', (string) $id);
    }

    public function test_keeps_only_per_route_records(): void
    {
        config(['opskit.per_route' => 2]);
        $this->app->forgetInstance(\Opskit\Laravel\Store::class);
        foreach ([1, 2, 3] as $n) {
            $this->get('/users/'.$n)->assertOk();
        }
        $list = $this->get('/requests')->json();
        $this->assertSame(['/users/3', '/users/2'], array_column($list, 'path'));
        $this->get('/requests?limit=1')->assertJsonCount(1);
    }

    public function test_metrics_endpoint_renders_counter_and_histogram(): void
    {
        $this->get('/users/5')->assertOk();
        $this->get('/tidak-ada')->assertNotFound();

        $res = $this->get('/metrics')->assertOk();
        $this->assertSame(Metrics::CONTENT_TYPE, $res->headers->get('Content-Type'));
        $body = $res->getContent();
        $labels = 'method="GET",route="/users/{user}",status="200"';
        $this->assertStringContainsString("laravel_http_requests_total{{$labels}} 1\n", $body);
        $this->assertStringContainsString("laravel_http_request_duration_seconds_bucket{{$labels},le=\"+Inf\"} 1\n", $body);
        $this->assertStringContainsString("laravel_http_request_duration_seconds_count{{$labels}} 1\n", $body);
        $this->assertStringContainsString('laravel_http_requests_total{method="GET",route="(other)",status="404"} 1', $body);
        $this->assertStringNotContainsString('route="/metrics"', $body);
        $this->assertStringEndsWith("# EOF\n", $body);
    }

    public function test_endpoints_refuse_proxied_or_foreign_peers(): void
    {
        $this->internal('/requests', ['HTTP_X_FORWARDED_FOR' => '127.0.0.1'])->assertNotFound();
        $this->internal('/metrics', ['HTTP_X_FORWARDED_FOR' => '127.0.0.1'])->assertNotFound();
        $this->internal('/metrics', ['HTTP_FORWARDED' => 'for=127.0.0.1'])->assertNotFound();
        $this->internal('/metrics', ['HTTP_X_REAL_IP' => '127.0.0.1'])->assertNotFound();
        $this->internal('/metrics', ['REMOTE_ADDR' => '10.0.0.5'])->assertNotFound();
        $this->internal('/requests', ['REMOTE_ADDR' => '10.0.0.5'])->assertNotFound();
        $this->internal('/metrics', ['REMOTE_ADDR' => '::1'])->assertOk();
        $this->internal('/metrics', ['REMOTE_ADDR' => '127.0.0.1'])->assertOk();
    }

    /**
     * Satu request dengan variabel server sendiri (withHeaders/withServerVariables menetap
     * untuk request berikutnya dalam tes yang sama).
     *
     * @param  array<string, string>  $server
     */
    private function internal(string $uri, array $server): \Illuminate\Testing\TestResponse
    {
        return $this->call('GET', $uri, [], [], [], $server);
    }
}
