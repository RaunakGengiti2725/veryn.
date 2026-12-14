"""Inert conformance input for static analysis only. Do not execute it."""

from docflow.auth import AccessDenied, require_publisher
from docflow.auth import require_publisher as ensure_publisher
from docflow.store import db, publish


def straight(user, doc):
    require_publisher(user, doc)
    publish(doc)


def both_arms(user, doc, urgent):
    if urgent:
        require_publisher(user, doc)
    else:
        require_publisher(user, doc)
    publish(doc)


def alias(user, doc):
    target = doc
    require_publisher(user, doc)
    publish(target)


def stable_loop(user, doc, channels):
    require_publisher(user, doc)
    for _channel in channels:
        publish(doc)


def failure_exits(user, doc):
    try:
        require_publisher(user, doc)
    except AccessDenied:
        return
    publish(doc)


def imported_check(user, doc):
    ensure_publisher(user, doc)
    publish(doc)


def sql_key(user, doc, status):
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id])


async def loader_equal(user, doc_id, status):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc_id])


def wrong_resource(user, doc, draft):
    require_publisher(user, draft)
    publish(doc)


def wrong_principal(user, doc, reviewer):
    require_publisher(reviewer, doc)
    publish(doc)


def one_arm(user, doc, urgent):
    if urgent:
        require_publisher(user, doc)
    publish(doc)


def rebound(user, doc, draft):
    require_publisher(user, doc)
    doc = draft
    publish(doc)


def loop_rebound(user, doc, queue):
    require_publisher(user, doc)
    for item in queue:
        publish(doc)
        doc = item


def failure_swallowed(user, doc):
    try:
        require_publisher(user, doc)
    except AccessDenied:
        pass
    publish(doc)


def sql_wrong_key(user, doc, status, target_id):
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, target_id])


async def loader_other(user, doc_id, other_id, status):
    doc = await db.load_document(doc_id)
    other = await db.load_document(other_id)
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id])


def dynamic_call(user, doc, checks, kind):
    checks[kind](user, doc)
    publish(doc)


def shadowed_check(user, doc, hooks):
    require_publisher = hooks.lookup("publisher")
    require_publisher(user, doc)
    publish(doc)


def distinct_join(user, doc, draft, use_draft):
    if use_draft:
        require_publisher(user, draft)
        target = draft
    else:
        require_publisher(user, doc)
        target = doc
    publish(target)


def sql_nonliteral(user, doc, status, statement):
    require_publisher(user, doc)
    db.execute(statement, [status, doc.id])
