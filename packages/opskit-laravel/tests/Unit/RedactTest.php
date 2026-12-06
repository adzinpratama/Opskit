<?php

namespace Opskit\Laravel\Tests\Unit;

use Opskit\Laravel\Redact;
use PHPUnit\Framework\TestCase;

final class RedactTest extends TestCase
{
    public function test_referer_becomes_page_path(): void
    {
        $this->assertSame('/sesi/abc', Redact::refererPath('http://localhost:5173/sesi/abc?x=1#top'));
        $this->assertNull(Redact::refererPath('https://a.b'));
        $this->assertSame('/', Redact::refererPath('https://a.b/'));
        $this->assertSame('/kelola', Redact::refererPath('/kelola'));
        $this->assertNull(Redact::refererPath('garbage'));
        $this->assertNull(Redact::refererPath(null));
    }

    public function test_sensitive_query_values_are_redacted(): void
    {
        $this->assertSame(
            'page=2&code=[disensor]&access_token=[disensor]&q=hi',
            Redact::query('page=2&code=abc&access_token=x&q=hi'),
        );
        $this->assertSame('flag&API_KEY=[disensor]', Redact::query('flag&API_KEY=s3cr3t'));
    }

    public function test_credential_headers_are_redacted(): void
    {
        $list = Redact::headers([
            'cookie' => ['sid=secret'],
            'Authorization' => ['Bearer x'],
            'accept' => ['text/html', 'application/json'],
        ]);
        $this->assertContains(['cookie', '[disensor]'], $list);
        $this->assertContains(['authorization', '[disensor]'], $list);
        $this->assertContains(['accept', 'text/html'], $list);
        $this->assertContains(['accept', 'application/json'], $list);
    }

    public function test_clip_keeps_utf8_boundaries(): void
    {
        $this->assertSame('ab', Redact::clip('ab', 2));
        $this->assertSame('a…', Redact::clip('aé', 2));
        $this->assertSame('ab…', Redact::clip('abc', 2));
    }
}
