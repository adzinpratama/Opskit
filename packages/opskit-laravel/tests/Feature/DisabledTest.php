<?php

namespace Opskit\Laravel\Tests\Feature;

use Opskit\Laravel\Tests\TestCase;

final class DisabledTest extends TestCase
{
    protected bool $opskitEnabled = false;

    protected function defineRoutes($router): void
    {
        $router->get('/ping', fn () => 'pong');
    }

    public function test_nothing_is_exposed_or_recorded_when_disabled(): void
    {
        $this->get('/ping')->assertOk()->assertHeaderMissing('X-Request-Id');
        $this->get('/metrics')->assertNotFound();
        $this->get('/requests')->assertNotFound();
    }
}
