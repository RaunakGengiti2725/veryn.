<?php
// R5 A second registered GetDoc makes R1 ambiguous.
use Docs\DocServiceInterface;
use Spiral\RoadRunner\GRPC\Server;

class Second implements DocServiceInterface {
    public function GetDoc($ctx, $req) {}
}

function registerSecond(Server $server) {
    $server->registerService(DocServiceInterface::class, new Second());
}
