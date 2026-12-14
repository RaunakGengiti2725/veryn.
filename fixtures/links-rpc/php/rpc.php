<?php
// R1 GetDoc, R2 ListDocs, R3 wrong method, R4 wrong service,
// R6 dynamic method, R7 unregistered implementation, R8 lookalike.
use Docs\DocServiceInterface;
use Docs\DocServiceClient;
use Docs\UserServiceClient;
use Spiral\RoadRunner\GRPC\Server;

class DocImpl implements DocServiceInterface {
    public function GetDoc($ctx, $req) {}
    public function ListDocs($ctx, $req) {}
}

class Unregistered implements DocServiceInterface {
    public function DeleteDoc($ctx, $req) {}
}

function registerDocs(Server $server) {
    $server->registerService(DocServiceInterface::class, new DocImpl());
}

function calls($req, $opts, $name, $cache) {
    $host = 'svc.invalid:50051';
    $client = new DocServiceClient($host, $opts);
    $users = new UserServiceClient($host, $opts);
    $client->GetDoc($req);
    $client->ListDocs($req);
    $client->DeleteDoc($req);
    $users->GetDoc($req);
    $client->$name($req);
    $cache->GetDoc($req);
}
