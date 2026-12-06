<?php

use Illuminate\Support\Facades\Route;
use Opskit\Laravel\Http\Controllers\MetricsController;
use Opskit\Laravel\Http\Controllers\RequestsController;
use Opskit\Laravel\Http\OnlyInternal;

// Tanpa grup "web": tanpa sesi, cookie, dan CSRF. Nama rute berawalan "opskit." supaya
// RecordRequests tidak mencatat endpoint ini sendiri.
Route::prefix((string) config('opskit.path', ''))
    ->middleware(OnlyInternal::class)
    ->name('opskit.')
    ->group(function (): void {
        Route::get('metrics', MetricsController::class)->name('metrics');
        Route::get('requests', [RequestsController::class, 'index'])->name('requests');
        Route::get('requests/{seq}', [RequestsController::class, 'show'])
            ->where('seq', '[0-9]+')
            ->name('request');
    });
