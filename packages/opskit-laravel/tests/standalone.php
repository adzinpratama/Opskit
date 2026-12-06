<?php

// Pemeriksaan tanpa Laravel dan tanpa Composer: php tests/standalone.php
// Menguji Redact, Metrics, Capture, dan bentuk tests/fixtures/requests.json.

require __DIR__.'/../src/Redact.php';
require __DIR__.'/../src/Metrics.php';
require __DIR__.'/../src/Capture.php';

use Opskit\Laravel\Capture;
use Opskit\Laravel\Metrics;
use Opskit\Laravel\Redact;

$failures = 0;
$check = function (string $name, bool $ok) use (&$failures): void {
    echo ($ok ? 'ok    ' : 'GAGAL ').$name."\n";
    $failures += $ok ? 0 : 1;
};

$check('referer jadi path', Redact::refererPath('http://h/sesi/1?x#y') === '/sesi/1');
$check('referer tanpa path', Redact::refererPath('https://a.b') === null);
$check('referer root', Redact::refererPath('https://a.b/') === '/');
$check('referer relatif', Redact::refererPath('/kelola') === '/kelola');
$check('referer rusak', Redact::refererPath('garbage') === null);
$check('query disensor', Redact::query('page=2&code=abc&access_token=x&q=hi') === 'page=2&code=[disensor]&access_token=[disensor]&q=hi');
$check('header disensor', Redact::headers(['cookie' => ['a=b'], 'accept' => ['x']]) === [['cookie', '[disensor]'], ['accept', 'x']]);
$check('clip utf-8', Redact::clip('aé', 2) === 'a…');

$capture = new Capture;
$capture->begin();
$capture->addQuery('select 1', 1.0);
$capture->addQuery('select 1', 2.0);
$capture->addQuery('select 2', 0.5);
$capture->addLog('warning', 'stack', 'pelan');
$capture->addLog('info', 'stack', 'diabaikan');
$capture->addLog('critical', 'RuntimeException', 'gagal');
$out = $capture->finish();
$check('query berulang', array_column($out['queries'], 'repeated') === [2, 2, 1]);
$check('db_ms', abs($out['db_ms'] - 3.5) < 1e-9);
$check('level log', array_column($out['events'], 'level') === ['WARN', 'ERROR']);
$check('nonaktif setelah selesai', ! $capture->active());

$buckets = array_fill(0, count(Metrics::BUCKETS) + 1, 0);
$buckets[Metrics::bucketIndex(0.02)] = 2;
$buckets[Metrics::bucketIndex(100.0)] = 1;
$text = Metrics::render('laravel', [['method' => 'GET', 'route' => '/x/{id}', 'status' => 200, 'buckets' => $buckets, 'sum' => 100.04]]);
$check('counter', str_contains($text, "laravel_http_requests_total{method=\"GET\",route=\"/x/{id}\",status=\"200\"} 3\n"));
$check('bucket kumulatif', str_contains($text, 'le="0.025"} 2') && str_contains($text, 'le="60.0"} 2') && str_contains($text, 'le="+Inf"} 3'));
$check('sum', str_contains($text, '_sum{method="GET",route="/x/{id}",status="200"} 100.04'));
$check('# EOF', str_ends_with($text, "# EOF\n"));

$fixture = json_decode((string) file_get_contents(__DIR__.'/fixtures/requests.json'), true);
$required = ['seq', 'request_id', 'method', 'route', 'path', 'query', 'page', 'status', 'request_headers',
    'response_headers', 'started_ms', 'duration_ms', 'queries', 'queries_dropped', 'db_ms', 'events'];
$check('fixture lengkap', is_array($fixture) && $fixture !== [] && array_reduce(
    $fixture,
    fn (bool $ok, array $r): bool => $ok && array_keys($r) === $required && $r['queries'] !== [],
    true,
));

echo $failures === 0 ? "\nsemua lolos\n" : "\n{$failures} gagal\n";
exit($failures === 0 ? 0 : 1);
