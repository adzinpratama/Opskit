<?php

namespace Opskit\Laravel\Tests\Unit;

use Opskit\Laravel\Metrics;
use PHPUnit\Framework\TestCase;

final class MetricsTest extends TestCase
{
    public function test_renders_counter_and_cumulative_histogram(): void
    {
        $buckets = array_fill(0, count(Metrics::BUCKETS) + 1, 0);
        $buckets[Metrics::bucketIndex(0.003)]++;
        $buckets[Metrics::bucketIndex(0.2)]++;
        $buckets[Metrics::bucketIndex(99.0)]++;
        $out = Metrics::render('laravel', [[
            'method' => 'GET', 'route' => '/users/{user}', 'status' => 200,
            'buckets' => $buckets, 'sum' => 99.203,
        ]]);
        $labels = 'method="GET",route="/users/{user}",status="200"';

        $this->assertStringContainsString("# TYPE laravel_http_requests counter\n", $out);
        $this->assertStringContainsString("laravel_http_requests_total{{$labels}} 3\n", $out);
        $this->assertStringContainsString("# TYPE laravel_http_request_duration_seconds histogram\n", $out);
        $this->assertStringContainsString("laravel_http_request_duration_seconds_bucket{{$labels},le=\"0.005\"} 1\n", $out);
        $this->assertStringContainsString("laravel_http_request_duration_seconds_bucket{{$labels},le=\"0.25\"} 2\n", $out);
        $this->assertStringContainsString("laravel_http_request_duration_seconds_bucket{{$labels},le=\"60.0\"} 2\n", $out);
        $this->assertStringContainsString("laravel_http_request_duration_seconds_bucket{{$labels},le=\"+Inf\"} 3\n", $out);
        $this->assertStringContainsString("laravel_http_request_duration_seconds_sum{{$labels}} 99.203\n", $out);
        $this->assertStringContainsString("laravel_http_request_duration_seconds_count{{$labels}} 3\n", $out);
        $this->assertStringEndsWith("# EOF\n", $out);
        $this->assertSame(15, substr_count($out, '_bucket{'));
    }

    public function test_escapes_labels_and_sanitizes_prefix(): void
    {
        $out = Metrics::render('my-app', [[
            'method' => 'GET', 'route' => "/a\"b\\c\nd", 'status' => 500,
            'buckets' => [1], 'sum' => 0.001,
        ]]);
        $this->assertStringContainsString('my_app_http_requests_total{method="GET",route="/a\"b\\\\c\nd",status="500"} 1', $out);
    }

    public function test_numbers_have_no_exponent(): void
    {
        $this->assertSame('1.0', Metrics::number(1.0));
        $this->assertSame('0.000001', Metrics::number(0.000001));
        $this->assertSame('0.0', Metrics::number(0.0));
        $this->assertSame('+Inf', Metrics::number(INF));
    }
}
