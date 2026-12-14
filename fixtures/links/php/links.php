<?php
// 1 parameter GET; 2 POST; 3 wrong method; 4 wrong path; 5 ambiguous;
// 6 dynamic path; 7 dynamic method; 8 lookalike; 9 mounted router.
use GuzzleHttp\Client;
use Illuminate\Support\Facades\Route;

// Anonymous handlers have no symbol in the route records.
// The prefix applies only to the final registration.
function routes() {
    Route::get('/docs/{id}', function ($id) {});
    Route::post('/docs', function () {});
    Route::get('/docs/new', function () {});
    Route::prefix('/api')->group(function () {
        Route::get('/list', function () {});
    });
}

function calls($url, $method, $cache) {
    $http = new Client();
    $http->request('GET', 'http://svc.invalid/docs/42?view=full');
    $http->request('POST', 'http://svc.invalid/docs');
    $http->request('POST', 'http://svc.invalid/docs/42');
    $http->request('GET', 'http://svc.invalid/Docs/42');
    $http->request('GET', 'http://svc.invalid/docs/new');
    $http->request('GET', $url);
    $http->request($method, 'http://svc.invalid/docs');
    $cache->get('/docs');
}
