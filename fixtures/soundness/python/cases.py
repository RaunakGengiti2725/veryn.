"""Inert conformance input for static analysis only. Do not execute it."""

from docflow.auth import AccessDenied, require_publisher
from docflow.auth import require_publisher as ensure_publisher
from docflow.store import db, publish


async def straight_c0(user, doc_id):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    publish(doc)


async def both_arms_c0(user, doc_id, urgent):
    doc = await db.load_document(doc_id)
    if urgent:
        require_publisher(user, doc)
    else:
        require_publisher(user, doc)
    publish(doc)


async def alias_c0(user, doc_id):
    doc = await db.load_document(doc_id)
    target = doc
    require_publisher(user, doc)
    publish(target)


def stable_loop_c0(user, doc, channels):
    require_publisher(user, doc)
    for _channel in channels:
        publish(doc)


async def failure_exits_c0(user, doc_id):
    doc = await db.load_document(doc_id)
    try:
        require_publisher(user, doc)
    except AccessDenied:
        return
    publish(doc)


async def imported_check_c0(user, doc_id):
    doc = await db.load_document(doc_id)
    ensure_publisher(user, doc)
    publish(doc)


async def sql_key_c0(user, doc_id, status):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id])


async def loader_equal_c0(user, doc_id, status):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc_id])


async def wrong_resource_c0(user, doc_id, draft_id):
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    require_publisher(user, draft)
    publish(doc)


async def wrong_principal_c0(user, doc_id, reviewer):
    doc = await db.load_document(doc_id)
    require_publisher(reviewer, doc)
    publish(doc)


async def one_arm_c0(user, doc_id, urgent):
    doc = await db.load_document(doc_id)
    if urgent:
        require_publisher(user, doc)
    publish(doc)


async def rebound_c0(user, doc_id, draft_id):
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    doc = draft
    publish(doc)


def loop_rebound_c0(user, doc, queue):
    require_publisher(user, doc)
    for item in queue:
        publish(doc)
        doc = item


async def failure_swallowed_c0(user, doc_id):
    doc = await db.load_document(doc_id)
    try:
        require_publisher(user, doc)
    except AccessDenied:
        pass
    publish(doc)


async def sql_wrong_key_c0(user, doc_id, status, target_id):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, target_id])


async def loader_other_c0(user, doc_id, other_id, status):
    doc = await db.load_document(doc_id)
    other = await db.load_document(other_id)
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id])


async def dynamic_call_c0(user, doc_id, checks, kind):
    doc = await db.load_document(doc_id)
    checks[kind](user, doc)
    publish(doc)


async def shadowed_check_c0(user, doc_id, hooks):
    doc = await db.load_document(doc_id)
    require_publisher = hooks.lookup("publisher")
    require_publisher(user, doc)
    publish(doc)


async def distinct_join_c0(user, doc_id, draft_id, use_draft):
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    if use_draft:
        require_publisher(user, draft)
        target = draft
    else:
        require_publisher(user, doc)
        target = doc
    publish(target)


async def sql_nonliteral_c0(user, doc_id, status, statement):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    db.execute(statement, [status, doc.id])


async def straight_c1(user, doc_id):
    doc = await db.load_document(doc_id)
    if True:
        require_publisher(user, doc)
        publish(doc)


async def both_arms_c1(user, doc_id, urgent):
    doc = await db.load_document(doc_id)
    if True:
        if urgent:
            require_publisher(user, doc)
        else:
            require_publisher(user, doc)
        publish(doc)


async def alias_c1(user, doc_id):
    doc = await db.load_document(doc_id)
    if True:
        target = doc
        require_publisher(user, doc)
        publish(target)


def stable_loop_c1(user, doc, channels):
    if True:
        require_publisher(user, doc)
        for _channel in channels:
            publish(doc)


async def failure_exits_c1(user, doc_id):
    doc = await db.load_document(doc_id)
    if True:
        try:
            require_publisher(user, doc)
        except AccessDenied:
            return
        publish(doc)


async def imported_check_c1(user, doc_id):
    doc = await db.load_document(doc_id)
    if True:
        ensure_publisher(user, doc)
        publish(doc)


async def sql_key_c1(user, doc_id, status):
    doc = await db.load_document(doc_id)
    if True:
        require_publisher(user, doc)
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id])


async def loader_equal_c1(user, doc_id, status):
    doc = await db.load_document(doc_id)
    if True:
        require_publisher(user, doc)
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc_id])


async def wrong_resource_c1(user, doc_id, draft_id):
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    if True:
        require_publisher(user, draft)
        publish(doc)


async def wrong_principal_c1(user, doc_id, reviewer):
    doc = await db.load_document(doc_id)
    if True:
        require_publisher(reviewer, doc)
        publish(doc)


async def one_arm_c1(user, doc_id, urgent):
    doc = await db.load_document(doc_id)
    if True:
        if urgent:
            require_publisher(user, doc)
        publish(doc)


async def rebound_c1(user, doc_id, draft_id):
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    if True:
        require_publisher(user, doc)
        doc = draft
        publish(doc)


def loop_rebound_c1(user, doc, queue):
    if True:
        require_publisher(user, doc)
        for item in queue:
            publish(doc)
            doc = item


async def failure_swallowed_c1(user, doc_id):
    doc = await db.load_document(doc_id)
    if True:
        try:
            require_publisher(user, doc)
        except AccessDenied:
            pass
        publish(doc)


async def sql_wrong_key_c1(user, doc_id, status, target_id):
    doc = await db.load_document(doc_id)
    if True:
        require_publisher(user, doc)
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, target_id])


async def loader_other_c1(user, doc_id, other_id, status):
    doc = await db.load_document(doc_id)
    other = await db.load_document(other_id)
    if True:
        require_publisher(user, doc)
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id])


async def dynamic_call_c1(user, doc_id, checks, kind):
    doc = await db.load_document(doc_id)
    if True:
        checks[kind](user, doc)
        publish(doc)


async def shadowed_check_c1(user, doc_id, hooks):
    doc = await db.load_document(doc_id)
    if True:
        require_publisher = hooks.lookup("publisher")
        require_publisher(user, doc)
        publish(doc)


async def distinct_join_c1(user, doc_id, draft_id, use_draft):
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    if True:
        if use_draft:
            require_publisher(user, draft)
            target = draft
        else:
            require_publisher(user, doc)
            target = doc
        publish(target)


async def sql_nonliteral_c1(user, doc_id, status, statement):
    doc = await db.load_document(doc_id)
    if True:
        require_publisher(user, doc)
        db.execute(statement, [status, doc.id])


async def straight_c2(user, doc_id, flag):
    doc = await db.load_document(doc_id)
    if flag:
        require_publisher(user, doc)
        publish(doc)


async def both_arms_c2(user, doc_id, urgent, flag):
    doc = await db.load_document(doc_id)
    if flag:
        if urgent:
            require_publisher(user, doc)
        else:
            require_publisher(user, doc)
        publish(doc)


async def alias_c2(user, doc_id, flag):
    doc = await db.load_document(doc_id)
    if flag:
        target = doc
        require_publisher(user, doc)
        publish(target)


def stable_loop_c2(user, doc, channels, flag):
    if flag:
        require_publisher(user, doc)
        for _channel in channels:
            publish(doc)


async def failure_exits_c2(user, doc_id, flag):
    doc = await db.load_document(doc_id)
    if flag:
        try:
            require_publisher(user, doc)
        except AccessDenied:
            return
        publish(doc)


async def imported_check_c2(user, doc_id, flag):
    doc = await db.load_document(doc_id)
    if flag:
        ensure_publisher(user, doc)
        publish(doc)


async def sql_key_c2(user, doc_id, status, flag):
    doc = await db.load_document(doc_id)
    if flag:
        require_publisher(user, doc)
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id])


async def loader_equal_c2(user, doc_id, status, flag):
    doc = await db.load_document(doc_id)
    if flag:
        require_publisher(user, doc)
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc_id])


async def wrong_resource_c2(user, doc_id, draft_id, flag):
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    if flag:
        require_publisher(user, draft)
        publish(doc)


async def wrong_principal_c2(user, doc_id, reviewer, flag):
    doc = await db.load_document(doc_id)
    if flag:
        require_publisher(reviewer, doc)
        publish(doc)


async def one_arm_c2(user, doc_id, urgent, flag):
    doc = await db.load_document(doc_id)
    if flag:
        if urgent:
            require_publisher(user, doc)
        publish(doc)


async def rebound_c2(user, doc_id, draft_id, flag):
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    if flag:
        require_publisher(user, doc)
        doc = draft
        publish(doc)


def loop_rebound_c2(user, doc, queue, flag):
    if flag:
        require_publisher(user, doc)
        for item in queue:
            publish(doc)
            doc = item


async def failure_swallowed_c2(user, doc_id, flag):
    doc = await db.load_document(doc_id)
    if flag:
        try:
            require_publisher(user, doc)
        except AccessDenied:
            pass
        publish(doc)


async def sql_wrong_key_c2(user, doc_id, status, target_id, flag):
    doc = await db.load_document(doc_id)
    if flag:
        require_publisher(user, doc)
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, target_id])


async def loader_other_c2(user, doc_id, other_id, status, flag):
    doc = await db.load_document(doc_id)
    other = await db.load_document(other_id)
    if flag:
        require_publisher(user, doc)
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id])


async def dynamic_call_c2(user, doc_id, checks, kind, flag):
    doc = await db.load_document(doc_id)
    if flag:
        checks[kind](user, doc)
        publish(doc)


async def shadowed_check_c2(user, doc_id, hooks, flag):
    doc = await db.load_document(doc_id)
    if flag:
        require_publisher = hooks.lookup("publisher")
        require_publisher(user, doc)
        publish(doc)


async def distinct_join_c2(user, doc_id, draft_id, use_draft, flag):
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    if flag:
        if use_draft:
            require_publisher(user, draft)
            target = draft
        else:
            require_publisher(user, doc)
            target = doc
        publish(target)


async def sql_nonliteral_c2(user, doc_id, status, statement, flag):
    doc = await db.load_document(doc_id)
    if flag:
        require_publisher(user, doc)
        db.execute(statement, [status, doc.id])


async def straight_c3(user, doc_id, skip):
    if skip:
        return
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    publish(doc)


async def both_arms_c3(user, doc_id, urgent, skip):
    if skip:
        return
    doc = await db.load_document(doc_id)
    if urgent:
        require_publisher(user, doc)
    else:
        require_publisher(user, doc)
    publish(doc)


async def alias_c3(user, doc_id, skip):
    if skip:
        return
    doc = await db.load_document(doc_id)
    target = doc
    require_publisher(user, doc)
    publish(target)


def stable_loop_c3(user, doc, channels, skip):
    if skip:
        return
    require_publisher(user, doc)
    for _channel in channels:
        publish(doc)


async def failure_exits_c3(user, doc_id, skip):
    if skip:
        return
    doc = await db.load_document(doc_id)
    try:
        require_publisher(user, doc)
    except AccessDenied:
        return
    publish(doc)


async def imported_check_c3(user, doc_id, skip):
    if skip:
        return
    doc = await db.load_document(doc_id)
    ensure_publisher(user, doc)
    publish(doc)


async def sql_key_c3(user, doc_id, status, skip):
    if skip:
        return
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id])


async def loader_equal_c3(user, doc_id, status, skip):
    if skip:
        return
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc_id])


async def wrong_resource_c3(user, doc_id, draft_id, skip):
    if skip:
        return
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    require_publisher(user, draft)
    publish(doc)


async def wrong_principal_c3(user, doc_id, reviewer, skip):
    if skip:
        return
    doc = await db.load_document(doc_id)
    require_publisher(reviewer, doc)
    publish(doc)


async def one_arm_c3(user, doc_id, urgent, skip):
    if skip:
        return
    doc = await db.load_document(doc_id)
    if urgent:
        require_publisher(user, doc)
    publish(doc)


async def rebound_c3(user, doc_id, draft_id, skip):
    if skip:
        return
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    doc = draft
    publish(doc)


def loop_rebound_c3(user, doc, queue, skip):
    if skip:
        return
    require_publisher(user, doc)
    for item in queue:
        publish(doc)
        doc = item


async def failure_swallowed_c3(user, doc_id, skip):
    if skip:
        return
    doc = await db.load_document(doc_id)
    try:
        require_publisher(user, doc)
    except AccessDenied:
        pass
    publish(doc)


async def sql_wrong_key_c3(user, doc_id, status, target_id, skip):
    if skip:
        return
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, target_id])


async def loader_other_c3(user, doc_id, other_id, status, skip):
    if skip:
        return
    doc = await db.load_document(doc_id)
    other = await db.load_document(other_id)
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id])


async def dynamic_call_c3(user, doc_id, checks, kind, skip):
    if skip:
        return
    doc = await db.load_document(doc_id)
    checks[kind](user, doc)
    publish(doc)


async def shadowed_check_c3(user, doc_id, hooks, skip):
    if skip:
        return
    doc = await db.load_document(doc_id)
    require_publisher = hooks.lookup("publisher")
    require_publisher(user, doc)
    publish(doc)


async def distinct_join_c3(user, doc_id, draft_id, use_draft, skip):
    if skip:
        return
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    if use_draft:
        require_publisher(user, draft)
        target = draft
    else:
        require_publisher(user, doc)
        target = doc
    publish(target)


async def sql_nonliteral_c3(user, doc_id, status, statement, skip):
    if skip:
        return
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    db.execute(statement, [status, doc.id])


async def straight_c4(user, doc_id):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    target = doc
    publish(target)


async def both_arms_c4(user, doc_id, urgent):
    doc = await db.load_document(doc_id)
    if urgent:
        require_publisher(user, doc)
    else:
        require_publisher(user, doc)
    target = doc
    publish(target)


async def alias_c4(user, doc_id):
    doc = await db.load_document(doc_id)
    first = doc
    require_publisher(user, doc)
    target = first
    publish(target)


def stable_loop_c4(user, doc, channels):
    require_publisher(user, doc)
    for _channel in channels:
        target = doc
        publish(target)


async def failure_exits_c4(user, doc_id):
    doc = await db.load_document(doc_id)
    try:
        require_publisher(user, doc)
    except AccessDenied:
        return
    target = doc
    publish(target)


async def imported_check_c4(user, doc_id):
    doc = await db.load_document(doc_id)
    ensure_publisher(user, doc)
    target = doc
    publish(target)


async def wrong_resource_c4(user, doc_id, draft_id):
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    require_publisher(user, draft)
    target = doc
    publish(target)


async def wrong_principal_c4(user, doc_id, reviewer):
    doc = await db.load_document(doc_id)
    require_publisher(reviewer, doc)
    target = doc
    publish(target)


async def one_arm_c4(user, doc_id, urgent):
    doc = await db.load_document(doc_id)
    if urgent:
        require_publisher(user, doc)
    target = doc
    publish(target)


async def rebound_c4(user, doc_id, draft_id):
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    doc = draft
    target = doc
    publish(target)


def loop_rebound_c4(user, doc, queue):
    require_publisher(user, doc)
    for item in queue:
        target = doc
        publish(target)
        doc = item


async def failure_swallowed_c4(user, doc_id):
    doc = await db.load_document(doc_id)
    try:
        require_publisher(user, doc)
    except AccessDenied:
        pass
    target = doc
    publish(target)


async def dynamic_call_c4(user, doc_id, checks, kind):
    doc = await db.load_document(doc_id)
    checks[kind](user, doc)
    target = doc
    publish(target)


async def shadowed_check_c4(user, doc_id, hooks):
    doc = await db.load_document(doc_id)
    require_publisher = hooks.lookup("publisher")
    require_publisher(user, doc)
    target = doc
    publish(target)


async def both_arms_c5(user, doc_id, urgent, channels):
    doc = await db.load_document(doc_id)
    if urgent:
        require_publisher(user, doc)
    else:
        require_publisher(user, doc)
    for _channel in channels:
        publish(doc)


async def alias_c5(user, doc_id, channels):
    doc = await db.load_document(doc_id)
    target = doc
    require_publisher(user, doc)
    for _channel in channels:
        publish(target)


async def failure_exits_c5(user, doc_id, channels):
    doc = await db.load_document(doc_id)
    try:
        require_publisher(user, doc)
    except AccessDenied:
        return
    for _channel in channels:
        publish(doc)


async def imported_check_c5(user, doc_id, channels):
    doc = await db.load_document(doc_id)
    ensure_publisher(user, doc)
    for _channel in channels:
        publish(doc)


async def sql_key_c5(user, doc_id, status, channels):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    for _channel in channels:
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id])


async def loader_equal_c5(user, doc_id, status, channels):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    for _channel in channels:
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc_id])


async def wrong_resource_c5(user, doc_id, draft_id, channels):
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    require_publisher(user, draft)
    for _channel in channels:
        publish(doc)


async def wrong_principal_c5(user, doc_id, reviewer, channels):
    doc = await db.load_document(doc_id)
    require_publisher(reviewer, doc)
    for _channel in channels:
        publish(doc)


async def one_arm_c5(user, doc_id, urgent, channels):
    doc = await db.load_document(doc_id)
    if urgent:
        require_publisher(user, doc)
    for _channel in channels:
        publish(doc)


async def rebound_c5(user, doc_id, draft_id, channels):
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    doc = draft
    for _channel in channels:
        publish(doc)


async def failure_swallowed_c5(user, doc_id, channels):
    doc = await db.load_document(doc_id)
    try:
        require_publisher(user, doc)
    except AccessDenied:
        pass
    for _channel in channels:
        publish(doc)


async def sql_wrong_key_c5(user, doc_id, status, target_id, channels):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    for _channel in channels:
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, target_id])


async def loader_other_c5(user, doc_id, other_id, status, channels):
    doc = await db.load_document(doc_id)
    other = await db.load_document(other_id)
    require_publisher(user, doc)
    for _channel in channels:
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id])


async def dynamic_call_c5(user, doc_id, checks, kind, channels):
    doc = await db.load_document(doc_id)
    checks[kind](user, doc)
    for _channel in channels:
        publish(doc)


async def shadowed_check_c5(user, doc_id, hooks, channels):
    doc = await db.load_document(doc_id)
    require_publisher = hooks.lookup("publisher")
    require_publisher(user, doc)
    for _channel in channels:
        publish(doc)


async def distinct_join_c5(user, doc_id, draft_id, use_draft, channels):
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    if use_draft:
        require_publisher(user, draft)
        target = draft
    else:
        require_publisher(user, doc)
        target = doc
    for _channel in channels:
        publish(target)


async def sql_nonliteral_c5(user, doc_id, status, statement, channels):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    for _channel in channels:
        db.execute(statement, [status, doc.id])


async def both_arms_c6(user, doc_id, urgent):
    doc = await db.load_document(doc_id)
    if urgent:
        ensure_publisher(user, doc)
    else:
        ensure_publisher(user, doc)
    publish(doc)


async def alias_c6(user, doc_id):
    doc = await db.load_document(doc_id)
    target = doc
    ensure_publisher(user, doc)
    publish(target)


async def failure_exits_c6(user, doc_id):
    doc = await db.load_document(doc_id)
    try:
        ensure_publisher(user, doc)
    except AccessDenied:
        return
    publish(doc)


async def sql_key_c6(user, doc_id, status):
    doc = await db.load_document(doc_id)
    ensure_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id])


async def loader_equal_c6(user, doc_id, status):
    doc = await db.load_document(doc_id)
    ensure_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc_id])


async def wrong_resource_c6(user, doc_id, draft_id):
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    ensure_publisher(user, draft)
    publish(doc)


async def wrong_principal_c6(user, doc_id, reviewer):
    doc = await db.load_document(doc_id)
    ensure_publisher(reviewer, doc)
    publish(doc)


async def one_arm_c6(user, doc_id, urgent):
    doc = await db.load_document(doc_id)
    if urgent:
        ensure_publisher(user, doc)
    publish(doc)


async def rebound_c6(user, doc_id, draft_id):
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    ensure_publisher(user, doc)
    doc = draft
    publish(doc)


def loop_rebound_c6(user, doc, queue):
    ensure_publisher(user, doc)
    for item in queue:
        publish(doc)
        doc = item


async def failure_swallowed_c6(user, doc_id):
    doc = await db.load_document(doc_id)
    try:
        ensure_publisher(user, doc)
    except AccessDenied:
        pass
    publish(doc)


async def sql_wrong_key_c6(user, doc_id, status, target_id):
    doc = await db.load_document(doc_id)
    ensure_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, target_id])


async def loader_other_c6(user, doc_id, other_id, status):
    doc = await db.load_document(doc_id)
    other = await db.load_document(other_id)
    ensure_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id])


async def distinct_join_c6(user, doc_id, draft_id, use_draft):
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    if use_draft:
        ensure_publisher(user, draft)
        target = draft
    else:
        ensure_publisher(user, doc)
        target = doc
    publish(target)


async def sql_nonliteral_c6(user, doc_id, status, statement):
    doc = await db.load_document(doc_id)
    ensure_publisher(user, doc)
    db.execute(statement, [status, doc.id])


async def straight_c7(user, doc_id, skip):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    if skip:
        return
    publish(doc)


async def both_arms_c7(user, doc_id, urgent, skip):
    doc = await db.load_document(doc_id)
    if urgent:
        require_publisher(user, doc)
    else:
        require_publisher(user, doc)
    if skip:
        return
    publish(doc)


async def alias_c7(user, doc_id, skip):
    doc = await db.load_document(doc_id)
    target = doc
    require_publisher(user, doc)
    if skip:
        return
    publish(target)


def stable_loop_c7(user, doc, channels, skip):
    require_publisher(user, doc)
    for _channel in channels:
        if skip:
            return
        publish(doc)


async def failure_exits_c7(user, doc_id, skip):
    doc = await db.load_document(doc_id)
    try:
        require_publisher(user, doc)
    except AccessDenied:
        return
    if skip:
        return
    publish(doc)


async def imported_check_c7(user, doc_id, skip):
    doc = await db.load_document(doc_id)
    ensure_publisher(user, doc)
    if skip:
        return
    publish(doc)


async def sql_key_c7(user, doc_id, status, skip):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    if skip:
        return
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id])


async def loader_equal_c7(user, doc_id, status, skip):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    if skip:
        return
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc_id])


async def wrong_resource_c7(user, doc_id, draft_id, skip):
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    require_publisher(user, draft)
    if skip:
        return
    publish(doc)


async def wrong_principal_c7(user, doc_id, reviewer, skip):
    doc = await db.load_document(doc_id)
    require_publisher(reviewer, doc)
    if skip:
        return
    publish(doc)


async def one_arm_c7(user, doc_id, urgent, skip):
    doc = await db.load_document(doc_id)
    if urgent:
        require_publisher(user, doc)
    if skip:
        return
    publish(doc)


async def rebound_c7(user, doc_id, draft_id, skip):
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    doc = draft
    if skip:
        return
    publish(doc)


def loop_rebound_c7(user, doc, queue, skip):
    require_publisher(user, doc)
    for item in queue:
        if skip:
            return
        publish(doc)
        doc = item


async def failure_swallowed_c7(user, doc_id, skip):
    doc = await db.load_document(doc_id)
    try:
        require_publisher(user, doc)
    except AccessDenied:
        pass
    if skip:
        return
    publish(doc)


async def sql_wrong_key_c7(user, doc_id, status, target_id, skip):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    if skip:
        return
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, target_id])


async def loader_other_c7(user, doc_id, other_id, status, skip):
    doc = await db.load_document(doc_id)
    other = await db.load_document(other_id)
    require_publisher(user, doc)
    if skip:
        return
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id])


async def dynamic_call_c7(user, doc_id, checks, kind, skip):
    doc = await db.load_document(doc_id)
    checks[kind](user, doc)
    if skip:
        return
    publish(doc)


async def shadowed_check_c7(user, doc_id, hooks, skip):
    doc = await db.load_document(doc_id)
    require_publisher = hooks.lookup("publisher")
    require_publisher(user, doc)
    if skip:
        return
    publish(doc)


async def distinct_join_c7(user, doc_id, draft_id, use_draft, skip):
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    if use_draft:
        require_publisher(user, draft)
        target = draft
    else:
        require_publisher(user, doc)
        target = doc
    if skip:
        return
    publish(target)


async def sql_nonliteral_c7(user, doc_id, status, statement, skip):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    if skip:
        return
    db.execute(statement, [status, doc.id])


async def straight_c8(user, note, doc_id):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    publish(doc)


async def both_arms_c8(user, note, doc_id, urgent):
    doc = await db.load_document(doc_id)
    if urgent:
        require_publisher(user, doc)
    else:
        require_publisher(user, doc)
    publish(doc)


async def alias_c8(user, note, doc_id):
    doc = await db.load_document(doc_id)
    target = doc
    require_publisher(user, doc)
    publish(target)


def stable_loop_c8(user, note, doc, channels):
    require_publisher(user, doc)
    for _channel in channels:
        publish(doc)


async def failure_exits_c8(user, note, doc_id):
    doc = await db.load_document(doc_id)
    try:
        require_publisher(user, doc)
    except AccessDenied:
        return
    publish(doc)


async def imported_check_c8(user, note, doc_id):
    doc = await db.load_document(doc_id)
    ensure_publisher(user, doc)
    publish(doc)


async def sql_key_c8(user, note, doc_id, status):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id])


async def loader_equal_c8(user, note, doc_id, status):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc_id])


async def wrong_resource_c8(user, note, doc_id, draft_id):
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    require_publisher(user, draft)
    publish(doc)


async def wrong_principal_c8(user, note, doc_id, reviewer):
    doc = await db.load_document(doc_id)
    require_publisher(reviewer, doc)
    publish(doc)


async def one_arm_c8(user, note, doc_id, urgent):
    doc = await db.load_document(doc_id)
    if urgent:
        require_publisher(user, doc)
    publish(doc)


async def rebound_c8(user, note, doc_id, draft_id):
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    doc = draft
    publish(doc)


def loop_rebound_c8(user, note, doc, queue):
    require_publisher(user, doc)
    for item in queue:
        publish(doc)
        doc = item


async def failure_swallowed_c8(user, note, doc_id):
    doc = await db.load_document(doc_id)
    try:
        require_publisher(user, doc)
    except AccessDenied:
        pass
    publish(doc)


async def sql_wrong_key_c8(user, note, doc_id, status, target_id):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, target_id])


async def loader_other_c8(user, note, doc_id, other_id, status):
    doc = await db.load_document(doc_id)
    other = await db.load_document(other_id)
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id])


async def dynamic_call_c8(user, note, doc_id, checks, kind):
    doc = await db.load_document(doc_id)
    checks[kind](user, doc)
    publish(doc)


async def shadowed_check_c8(user, note, doc_id, hooks):
    doc = await db.load_document(doc_id)
    require_publisher = hooks.lookup("publisher")
    require_publisher(user, doc)
    publish(doc)


async def distinct_join_c8(user, note, doc_id, draft_id, use_draft):
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    if use_draft:
        require_publisher(user, draft)
        target = draft
    else:
        require_publisher(user, doc)
        target = doc
    publish(target)


async def sql_nonliteral_c8(user, note, doc_id, status, statement):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    db.execute(statement, [status, doc.id])
