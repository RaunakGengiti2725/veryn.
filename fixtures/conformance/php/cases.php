<?php

// Inert conformance input for static analysis only. Do not execute it.

declare(strict_types=1);

namespace Docflow\Publishing;

use Docflow\Auth\AccessDenied;
use Docflow\Store\Db;

use function Docflow\Auth\require_publisher;
use function Docflow\Auth\require_publisher as ensure_publisher;
use function Docflow\Store\publish;

function straight($user, $doc): void
{
    require_publisher($user, $doc);
    publish($doc);
}

function both_arms($user, $doc, bool $urgent): void
{
    if ($urgent) {
        require_publisher($user, $doc);
    } else {
        require_publisher($user, $doc);
    }
    publish($doc);
}

function alias($user, $doc): void
{
    $target = $doc;
    require_publisher($user, $doc);
    publish($target);
}

function stable_loop($user, $doc, array $channels): void
{
    require_publisher($user, $doc);
    foreach ($channels as $channel) {
        publish($doc);
    }
}

function failure_exits($user, $doc): void
{
    try {
        require_publisher($user, $doc);
    } catch (AccessDenied) {
        return;
    }
    publish($doc);
}

function imported_check($user, $doc): void
{
    ensure_publisher($user, $doc);
    publish($doc);
}

function sql_key($user, $doc, string $status): void
{
    require_publisher($user, $doc);
    Db::execute('UPDATE documents SET status = $1 WHERE id = $2', [$status, $doc->id]);
}

function loader_equal($user, string $docId, string $status): void
{
    $doc = Db::loadDocument($docId);
    require_publisher($user, $doc);
    Db::execute('UPDATE documents SET status = $1 WHERE id = $2', [$status, $docId]);
}

function wrong_resource($user, $doc, $draft): void
{
    require_publisher($user, $draft);
    publish($doc);
}

function wrong_principal($user, $doc, $reviewer): void
{
    require_publisher($reviewer, $doc);
    publish($doc);
}

function one_arm($user, $doc, bool $urgent): void
{
    if ($urgent) {
        require_publisher($user, $doc);
    }
    publish($doc);
}

function rebound($user, $doc, $draft): void
{
    require_publisher($user, $doc);
    $doc = $draft;
    publish($doc);
}

function loop_rebound($user, $doc, array $queue): void
{
    require_publisher($user, $doc);
    foreach ($queue as $item) {
        publish($doc);
        $doc = $item;
    }
}

function failure_swallowed($user, $doc): void
{
    try {
        require_publisher($user, $doc);
    } catch (AccessDenied) {
        // The failure is ignored and publishing continues.
    }
    publish($doc);
}

function sql_wrong_key($user, $doc, string $status, string $targetId): void
{
    require_publisher($user, $doc);
    Db::execute('UPDATE documents SET status = $1 WHERE id = $2', [$status, $targetId]);
}

function loader_other($user, string $docId, string $otherId, string $status): void
{
    $doc = Db::loadDocument($docId);
    $other = Db::loadDocument($otherId);
    require_publisher($user, $doc);
    Db::execute('UPDATE documents SET status = $1 WHERE id = $2', [$status, $other->id]);
}

function dynamic_call($user, $doc, array $checks, string $kind): void
{
    $checks[$kind]($user, $doc);
    publish($doc);
}

function shadowed_check($user, $doc, $hooks): void
{
    $require_publisher = $hooks->lookup('publisher');
    $require_publisher($user, $doc);
    publish($doc);
}

function distinct_join($user, $doc, $draft, bool $useDraft): void
{
    if ($useDraft) {
        require_publisher($user, $draft);
        $target = $draft;
    } else {
        require_publisher($user, $doc);
        $target = $doc;
    }
    publish($target);
}

function sql_nonliteral($user, $doc, string $status, string $statement): void
{
    require_publisher($user, $doc);
    Db::execute($statement, [$status, $doc->id]);
}
