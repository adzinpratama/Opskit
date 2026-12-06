<?php

namespace Opskit\Laravel\Tests;

use Opskit\Laravel\OpskitServiceProvider;
use Orchestra\Testbench\TestCase as Orchestra;

abstract class TestCase extends Orchestra
{
    /** Diubah subclass untuk menguji keadaan mati. */
    protected bool $opskitEnabled = true;

    protected function setUp(): void
    {
        parent::setUp();
        // Store selain array bertahan antar-tes.
        $this->app['cache']->store()->flush();
    }

    protected function getPackageProviders($app): array
    {
        return [OpskitServiceProvider::class];
    }

    protected function getEnvironmentSetUp($app): void
    {
        $app['config']->set('opskit.enabled', $this->opskitEnabled);
        // OPSKIT_TEST_CACHE=file menguji jalur gembok dan increment store yang sebenarnya.
        $app['config']->set('cache.default', getenv('OPSKIT_TEST_CACHE') ?: 'array');
        $app['config']->set('logging.default', 'null');
        $app['config']->set('database.default', 'testing');
        $app['config']->set('database.connections.testing', [
            'driver' => 'sqlite',
            'database' => ':memory:',
            'prefix' => '',
        ]);
    }
}
