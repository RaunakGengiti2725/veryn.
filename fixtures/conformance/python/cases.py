"""Inert conformance input for static analysis only. Do not execute it."""

from docflow.auth import AccessDenied, require_publisher
from docflow.auth import require_publisher as ensure_publisher
from docflow.store import db, publish


async def straight(user, doc_id):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    publish(doc)


async def both_arms(user, doc_id, urgent):
    doc = await db.load_document(doc_id)
    if urgent:
        require_publisher(user, doc)
    else:
        require_publisher(user, doc)
    publish(doc)


async def alias(user, doc_id):
    doc = await db.load_document(doc_id)
    target = doc
    require_publisher(user, doc)
    publish(target)


def stable_loop(user, doc, channels):
    require_publisher(user, doc)
    for _channel in channels:
        publish(doc)


async def failure_exits(user, doc_id):
    doc = await db.load_document(doc_id)
    try:
        require_publisher(user, doc)
    except AccessDenied:
        return
    publish(doc)


async def imported_check(user, doc_id):
    doc = await db.load_document(doc_id)
    ensure_publisher(user, doc)
    publish(doc)


async def sql_key(user, doc_id, status):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id])


async def loader_equal(user, doc_id, status):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc_id])


async def wrong_resource(user, doc_id, draft_id):
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    require_publisher(user, draft)
    publish(doc)


async def wrong_principal(user, doc_id, reviewer):
    doc = await db.load_document(doc_id)
    require_publisher(reviewer, doc)
    publish(doc)


async def one_arm(user, doc_id, urgent):
    doc = await db.load_document(doc_id)
    if urgent:
        require_publisher(user, doc)
    publish(doc)


async def rebound(user, doc_id, draft_id):
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    doc = draft
    publish(doc)


def loop_rebound(user, doc, queue):
    require_publisher(user, doc)
    for item in queue:
        publish(doc)
        doc = item


async def failure_swallowed(user, doc_id):
    doc = await db.load_document(doc_id)
    try:
        require_publisher(user, doc)
    except AccessDenied:
        pass
    publish(doc)


async def sql_wrong_key(user, doc_id, status, target_id):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, target_id])


async def loader_other(user, doc_id, other_id, status):
    doc = await db.load_document(doc_id)
    other = await db.load_document(other_id)
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id])


async def dynamic_call(user, doc_id, checks, kind):
    doc = await db.load_document(doc_id)
    checks[kind](user, doc)
    publish(doc)


async def shadowed_check(user, doc_id, hooks):
    doc = await db.load_document(doc_id)
    require_publisher = hooks.lookup("publisher")
    require_publisher(user, doc)
    publish(doc)


async def distinct_join(user, doc_id, draft_id, use_draft):
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    if use_draft:
        require_publisher(user, draft)
        target = draft
    else:
        require_publisher(user, doc)
        target = doc
    publish(target)


async def sql_nonliteral(user, doc_id, status, statement):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    db.execute(statement, [status, doc.id])
