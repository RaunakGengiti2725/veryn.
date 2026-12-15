"""Inert conformance input for static analysis only. Do not execute it."""

from docflow.auth import AccessDenied, require_publisher
from docflow.auth import require_publisher as ensure_publisher
from docflow.store import db, publish


def straight_c0(user, doc):
    require_publisher(user, doc)
    publish(doc)


def both_arms_c0(user, doc, urgent):
    if urgent:
        require_publisher(user, doc)
    else:
        require_publisher(user, doc)
    publish(doc)


def alias_c0(user, doc):
    target = doc
    require_publisher(user, doc)
    publish(target)


def stable_loop_c0(user, doc, channels):
    require_publisher(user, doc)
    for _channel in channels:
        publish(doc)


def failure_exits_c0(user, doc):
    try:
        require_publisher(user, doc)
    except AccessDenied:
        return
    publish(doc)


def imported_check_c0(user, doc):
    ensure_publisher(user, doc)
    publish(doc)


def sql_key_c0(user, doc, status):
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id])


async def loader_equal_c0(user, doc_id, status):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc_id])


def wrong_resource_c0(user, doc, draft):
    require_publisher(user, draft)
    publish(doc)


def wrong_principal_c0(user, doc, reviewer):
    require_publisher(reviewer, doc)
    publish(doc)


def one_arm_c0(user, doc, urgent):
    if urgent:
        require_publisher(user, doc)
    publish(doc)


def rebound_c0(user, doc, draft):
    require_publisher(user, doc)
    doc = draft
    publish(doc)


def loop_rebound_c0(user, doc, queue):
    require_publisher(user, doc)
    for item in queue:
        publish(doc)
        doc = item


def failure_swallowed_c0(user, doc):
    try:
        require_publisher(user, doc)
    except AccessDenied:
        pass
    publish(doc)


def sql_wrong_key_c0(user, doc, status, target_id):
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, target_id])


async def loader_other_c0(user, doc_id, other_id, status):
    doc = await db.load_document(doc_id)
    other = await db.load_document(other_id)
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id])


def dynamic_call_c0(user, doc, checks, kind):
    checks[kind](user, doc)
    publish(doc)


def shadowed_check_c0(user, doc, hooks):
    require_publisher = hooks.lookup("publisher")
    require_publisher(user, doc)
    publish(doc)


def distinct_join_c0(user, doc, draft, use_draft):
    if use_draft:
        require_publisher(user, draft)
        target = draft
    else:
        require_publisher(user, doc)
        target = doc
    publish(target)


def sql_nonliteral_c0(user, doc, status, statement):
    require_publisher(user, doc)
    db.execute(statement, [status, doc.id])


def straight_c1(user, doc):
    if True:
        require_publisher(user, doc)
        publish(doc)


def both_arms_c1(user, doc, urgent):
    if True:
        if urgent:
            require_publisher(user, doc)
        else:
            require_publisher(user, doc)
        publish(doc)


def alias_c1(user, doc):
    if True:
        target = doc
        require_publisher(user, doc)
        publish(target)


def stable_loop_c1(user, doc, channels):
    if True:
        require_publisher(user, doc)
        for _channel in channels:
            publish(doc)


def failure_exits_c1(user, doc):
    if True:
        try:
            require_publisher(user, doc)
        except AccessDenied:
            return
        publish(doc)


def imported_check_c1(user, doc):
    if True:
        ensure_publisher(user, doc)
        publish(doc)


def sql_key_c1(user, doc, status):
    if True:
        require_publisher(user, doc)
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id])


async def loader_equal_c1(user, doc_id, status):
    if True:
        doc = await db.load_document(doc_id)
        require_publisher(user, doc)
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc_id])


def wrong_resource_c1(user, doc, draft):
    if True:
        require_publisher(user, draft)
        publish(doc)


def wrong_principal_c1(user, doc, reviewer):
    if True:
        require_publisher(reviewer, doc)
        publish(doc)


def one_arm_c1(user, doc, urgent):
    if True:
        if urgent:
            require_publisher(user, doc)
        publish(doc)


def rebound_c1(user, doc, draft):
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


def failure_swallowed_c1(user, doc):
    if True:
        try:
            require_publisher(user, doc)
        except AccessDenied:
            pass
        publish(doc)


def sql_wrong_key_c1(user, doc, status, target_id):
    if True:
        require_publisher(user, doc)
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, target_id])


async def loader_other_c1(user, doc_id, other_id, status):
    if True:
        doc = await db.load_document(doc_id)
        other = await db.load_document(other_id)
        require_publisher(user, doc)
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id])


def dynamic_call_c1(user, doc, checks, kind):
    if True:
        checks[kind](user, doc)
        publish(doc)


def shadowed_check_c1(user, doc, hooks):
    if True:
        require_publisher = hooks.lookup("publisher")
        require_publisher(user, doc)
        publish(doc)


def distinct_join_c1(user, doc, draft, use_draft):
    if True:
        if use_draft:
            require_publisher(user, draft)
            target = draft
        else:
            require_publisher(user, doc)
            target = doc
        publish(target)


def sql_nonliteral_c1(user, doc, status, statement):
    if True:
        require_publisher(user, doc)
        db.execute(statement, [status, doc.id])


def straight_c2(user, doc, flag):
    if flag:
        require_publisher(user, doc)
        publish(doc)


def both_arms_c2(user, doc, urgent, flag):
    if flag:
        if urgent:
            require_publisher(user, doc)
        else:
            require_publisher(user, doc)
        publish(doc)


def alias_c2(user, doc, flag):
    if flag:
        target = doc
        require_publisher(user, doc)
        publish(target)


def stable_loop_c2(user, doc, channels, flag):
    if flag:
        require_publisher(user, doc)
        for _channel in channels:
            publish(doc)


def failure_exits_c2(user, doc, flag):
    if flag:
        try:
            require_publisher(user, doc)
        except AccessDenied:
            return
        publish(doc)


def imported_check_c2(user, doc, flag):
    if flag:
        ensure_publisher(user, doc)
        publish(doc)


def sql_key_c2(user, doc, status, flag):
    if flag:
        require_publisher(user, doc)
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id])


async def loader_equal_c2(user, doc_id, status, flag):
    if flag:
        doc = await db.load_document(doc_id)
        require_publisher(user, doc)
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc_id])


def wrong_resource_c2(user, doc, draft, flag):
    if flag:
        require_publisher(user, draft)
        publish(doc)


def wrong_principal_c2(user, doc, reviewer, flag):
    if flag:
        require_publisher(reviewer, doc)
        publish(doc)


def one_arm_c2(user, doc, urgent, flag):
    if flag:
        if urgent:
            require_publisher(user, doc)
        publish(doc)


def rebound_c2(user, doc, draft, flag):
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


def failure_swallowed_c2(user, doc, flag):
    if flag:
        try:
            require_publisher(user, doc)
        except AccessDenied:
            pass
        publish(doc)


def sql_wrong_key_c2(user, doc, status, target_id, flag):
    if flag:
        require_publisher(user, doc)
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, target_id])


async def loader_other_c2(user, doc_id, other_id, status, flag):
    if flag:
        doc = await db.load_document(doc_id)
        other = await db.load_document(other_id)
        require_publisher(user, doc)
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id])


def dynamic_call_c2(user, doc, checks, kind, flag):
    if flag:
        checks[kind](user, doc)
        publish(doc)


def shadowed_check_c2(user, doc, hooks, flag):
    if flag:
        require_publisher = hooks.lookup("publisher")
        require_publisher(user, doc)
        publish(doc)


def distinct_join_c2(user, doc, draft, use_draft, flag):
    if flag:
        if use_draft:
            require_publisher(user, draft)
            target = draft
        else:
            require_publisher(user, doc)
            target = doc
        publish(target)


def sql_nonliteral_c2(user, doc, status, statement, flag):
    if flag:
        require_publisher(user, doc)
        db.execute(statement, [status, doc.id])


def straight_c3(user, doc, skip):
    if skip:
        return
    require_publisher(user, doc)
    publish(doc)


def both_arms_c3(user, doc, urgent, skip):
    if skip:
        return
    if urgent:
        require_publisher(user, doc)
    else:
        require_publisher(user, doc)
    publish(doc)


def alias_c3(user, doc, skip):
    if skip:
        return
    target = doc
    require_publisher(user, doc)
    publish(target)


def stable_loop_c3(user, doc, channels, skip):
    if skip:
        return
    require_publisher(user, doc)
    for _channel in channels:
        publish(doc)


def failure_exits_c3(user, doc, skip):
    if skip:
        return
    try:
        require_publisher(user, doc)
    except AccessDenied:
        return
    publish(doc)


def imported_check_c3(user, doc, skip):
    if skip:
        return
    ensure_publisher(user, doc)
    publish(doc)


def sql_key_c3(user, doc, status, skip):
    if skip:
        return
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id])


async def loader_equal_c3(user, doc_id, status, skip):
    if skip:
        return
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc_id])


def wrong_resource_c3(user, doc, draft, skip):
    if skip:
        return
    require_publisher(user, draft)
    publish(doc)


def wrong_principal_c3(user, doc, reviewer, skip):
    if skip:
        return
    require_publisher(reviewer, doc)
    publish(doc)


def one_arm_c3(user, doc, urgent, skip):
    if skip:
        return
    if urgent:
        require_publisher(user, doc)
    publish(doc)


def rebound_c3(user, doc, draft, skip):
    if skip:
        return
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


def failure_swallowed_c3(user, doc, skip):
    if skip:
        return
    try:
        require_publisher(user, doc)
    except AccessDenied:
        pass
    publish(doc)


def sql_wrong_key_c3(user, doc, status, target_id, skip):
    if skip:
        return
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, target_id])


async def loader_other_c3(user, doc_id, other_id, status, skip):
    if skip:
        return
    doc = await db.load_document(doc_id)
    other = await db.load_document(other_id)
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id])


def dynamic_call_c3(user, doc, checks, kind, skip):
    if skip:
        return
    checks[kind](user, doc)
    publish(doc)


def shadowed_check_c3(user, doc, hooks, skip):
    if skip:
        return
    require_publisher = hooks.lookup("publisher")
    require_publisher(user, doc)
    publish(doc)


def distinct_join_c3(user, doc, draft, use_draft, skip):
    if skip:
        return
    if use_draft:
        require_publisher(user, draft)
        target = draft
    else:
        require_publisher(user, doc)
        target = doc
    publish(target)


def sql_nonliteral_c3(user, doc, status, statement, skip):
    if skip:
        return
    require_publisher(user, doc)
    db.execute(statement, [status, doc.id])


def straight_c4(user, doc):
    require_publisher(user, doc)
    target = doc
    publish(target)


def both_arms_c4(user, doc, urgent):
    if urgent:
        require_publisher(user, doc)
    else:
        require_publisher(user, doc)
    target = doc
    publish(target)


def alias_c4(user, doc):
    first = doc
    require_publisher(user, doc)
    target = first
    publish(target)


def stable_loop_c4(user, doc, channels):
    require_publisher(user, doc)
    for _channel in channels:
        target = doc
        publish(target)


def failure_exits_c4(user, doc):
    try:
        require_publisher(user, doc)
    except AccessDenied:
        return
    target = doc
    publish(target)


def imported_check_c4(user, doc):
    ensure_publisher(user, doc)
    target = doc
    publish(target)


def wrong_resource_c4(user, doc, draft):
    require_publisher(user, draft)
    target = doc
    publish(target)


def wrong_principal_c4(user, doc, reviewer):
    require_publisher(reviewer, doc)
    target = doc
    publish(target)


def one_arm_c4(user, doc, urgent):
    if urgent:
        require_publisher(user, doc)
    target = doc
    publish(target)


def rebound_c4(user, doc, draft):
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


def failure_swallowed_c4(user, doc):
    try:
        require_publisher(user, doc)
    except AccessDenied:
        pass
    target = doc
    publish(target)


def dynamic_call_c4(user, doc, checks, kind):
    checks[kind](user, doc)
    target = doc
    publish(target)


def shadowed_check_c4(user, doc, hooks):
    require_publisher = hooks.lookup("publisher")
    require_publisher(user, doc)
    target = doc
    publish(target)


def both_arms_c5(user, doc, urgent, channels):
    if urgent:
        require_publisher(user, doc)
    else:
        require_publisher(user, doc)
    for _channel in channels:
        publish(doc)


def alias_c5(user, doc, channels):
    target = doc
    require_publisher(user, doc)
    for _channel in channels:
        publish(target)


def failure_exits_c5(user, doc, channels):
    try:
        require_publisher(user, doc)
    except AccessDenied:
        return
    for _channel in channels:
        publish(doc)


def imported_check_c5(user, doc, channels):
    ensure_publisher(user, doc)
    for _channel in channels:
        publish(doc)


def sql_key_c5(user, doc, status, channels):
    require_publisher(user, doc)
    for _channel in channels:
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id])


async def loader_equal_c5(user, doc_id, status, channels):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    for _channel in channels:
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc_id])


def wrong_resource_c5(user, doc, draft, channels):
    require_publisher(user, draft)
    for _channel in channels:
        publish(doc)


def wrong_principal_c5(user, doc, reviewer, channels):
    require_publisher(reviewer, doc)
    for _channel in channels:
        publish(doc)


def one_arm_c5(user, doc, urgent, channels):
    if urgent:
        require_publisher(user, doc)
    for _channel in channels:
        publish(doc)


def rebound_c5(user, doc, draft, channels):
    require_publisher(user, doc)
    doc = draft
    for _channel in channels:
        publish(doc)


def failure_swallowed_c5(user, doc, channels):
    try:
        require_publisher(user, doc)
    except AccessDenied:
        pass
    for _channel in channels:
        publish(doc)


def sql_wrong_key_c5(user, doc, status, target_id, channels):
    require_publisher(user, doc)
    for _channel in channels:
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, target_id])


async def loader_other_c5(user, doc_id, other_id, status, channels):
    doc = await db.load_document(doc_id)
    other = await db.load_document(other_id)
    require_publisher(user, doc)
    for _channel in channels:
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id])


def dynamic_call_c5(user, doc, checks, kind, channels):
    checks[kind](user, doc)
    for _channel in channels:
        publish(doc)


def shadowed_check_c5(user, doc, hooks, channels):
    require_publisher = hooks.lookup("publisher")
    require_publisher(user, doc)
    for _channel in channels:
        publish(doc)


def distinct_join_c5(user, doc, draft, use_draft, channels):
    if use_draft:
        require_publisher(user, draft)
        target = draft
    else:
        require_publisher(user, doc)
        target = doc
    for _channel in channels:
        publish(target)


def sql_nonliteral_c5(user, doc, status, statement, channels):
    require_publisher(user, doc)
    for _channel in channels:
        db.execute(statement, [status, doc.id])


def both_arms_c6(user, doc, urgent):
    if urgent:
        ensure_publisher(user, doc)
    else:
        ensure_publisher(user, doc)
    publish(doc)


def alias_c6(user, doc):
    target = doc
    ensure_publisher(user, doc)
    publish(target)


def failure_exits_c6(user, doc):
    try:
        ensure_publisher(user, doc)
    except AccessDenied:
        return
    publish(doc)


def sql_key_c6(user, doc, status):
    ensure_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id])


async def loader_equal_c6(user, doc_id, status):
    doc = await db.load_document(doc_id)
    ensure_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc_id])


def wrong_resource_c6(user, doc, draft):
    ensure_publisher(user, draft)
    publish(doc)


def wrong_principal_c6(user, doc, reviewer):
    ensure_publisher(reviewer, doc)
    publish(doc)


def one_arm_c6(user, doc, urgent):
    if urgent:
        ensure_publisher(user, doc)
    publish(doc)


def rebound_c6(user, doc, draft):
    ensure_publisher(user, doc)
    doc = draft
    publish(doc)


def loop_rebound_c6(user, doc, queue):
    ensure_publisher(user, doc)
    for item in queue:
        publish(doc)
        doc = item


def failure_swallowed_c6(user, doc):
    try:
        ensure_publisher(user, doc)
    except AccessDenied:
        pass
    publish(doc)


def sql_wrong_key_c6(user, doc, status, target_id):
    ensure_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, target_id])


async def loader_other_c6(user, doc_id, other_id, status):
    doc = await db.load_document(doc_id)
    other = await db.load_document(other_id)
    ensure_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id])


def distinct_join_c6(user, doc, draft, use_draft):
    if use_draft:
        ensure_publisher(user, draft)
        target = draft
    else:
        ensure_publisher(user, doc)
        target = doc
    publish(target)


def sql_nonliteral_c6(user, doc, status, statement):
    ensure_publisher(user, doc)
    db.execute(statement, [status, doc.id])


def straight_c7(user, doc, skip):
    require_publisher(user, doc)
    if skip:
        return
    publish(doc)


def both_arms_c7(user, doc, urgent, skip):
    if urgent:
        require_publisher(user, doc)
    else:
        require_publisher(user, doc)
    if skip:
        return
    publish(doc)


def alias_c7(user, doc, skip):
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


def failure_exits_c7(user, doc, skip):
    try:
        require_publisher(user, doc)
    except AccessDenied:
        return
    if skip:
        return
    publish(doc)


def imported_check_c7(user, doc, skip):
    ensure_publisher(user, doc)
    if skip:
        return
    publish(doc)


def sql_key_c7(user, doc, status, skip):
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


def wrong_resource_c7(user, doc, draft, skip):
    require_publisher(user, draft)
    if skip:
        return
    publish(doc)


def wrong_principal_c7(user, doc, reviewer, skip):
    require_publisher(reviewer, doc)
    if skip:
        return
    publish(doc)


def one_arm_c7(user, doc, urgent, skip):
    if urgent:
        require_publisher(user, doc)
    if skip:
        return
    publish(doc)


def rebound_c7(user, doc, draft, skip):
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


def failure_swallowed_c7(user, doc, skip):
    try:
        require_publisher(user, doc)
    except AccessDenied:
        pass
    if skip:
        return
    publish(doc)


def sql_wrong_key_c7(user, doc, status, target_id, skip):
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


def dynamic_call_c7(user, doc, checks, kind, skip):
    checks[kind](user, doc)
    if skip:
        return
    publish(doc)


def shadowed_check_c7(user, doc, hooks, skip):
    require_publisher = hooks.lookup("publisher")
    require_publisher(user, doc)
    if skip:
        return
    publish(doc)


def distinct_join_c7(user, doc, draft, use_draft, skip):
    if use_draft:
        require_publisher(user, draft)
        target = draft
    else:
        require_publisher(user, doc)
        target = doc
    if skip:
        return
    publish(target)


def sql_nonliteral_c7(user, doc, status, statement, skip):
    require_publisher(user, doc)
    if skip:
        return
    db.execute(statement, [status, doc.id])


def straight_c8(user, note, doc):
    require_publisher(user, doc)
    publish(doc)


def both_arms_c8(user, note, doc, urgent):
    if urgent:
        require_publisher(user, doc)
    else:
        require_publisher(user, doc)
    publish(doc)


def alias_c8(user, note, doc):
    target = doc
    require_publisher(user, doc)
    publish(target)


def stable_loop_c8(user, note, doc, channels):
    require_publisher(user, doc)
    for _channel in channels:
        publish(doc)


def failure_exits_c8(user, note, doc):
    try:
        require_publisher(user, doc)
    except AccessDenied:
        return
    publish(doc)


def imported_check_c8(user, note, doc):
    ensure_publisher(user, doc)
    publish(doc)


def sql_key_c8(user, note, doc, status):
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id])


async def loader_equal_c8(user, note, doc_id, status):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc_id])


def wrong_resource_c8(user, note, doc, draft):
    require_publisher(user, draft)
    publish(doc)


def wrong_principal_c8(user, note, doc, reviewer):
    require_publisher(reviewer, doc)
    publish(doc)


def one_arm_c8(user, note, doc, urgent):
    if urgent:
        require_publisher(user, doc)
    publish(doc)


def rebound_c8(user, note, doc, draft):
    require_publisher(user, doc)
    doc = draft
    publish(doc)


def loop_rebound_c8(user, note, doc, queue):
    require_publisher(user, doc)
    for item in queue:
        publish(doc)
        doc = item


def failure_swallowed_c8(user, note, doc):
    try:
        require_publisher(user, doc)
    except AccessDenied:
        pass
    publish(doc)


def sql_wrong_key_c8(user, note, doc, status, target_id):
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, target_id])


async def loader_other_c8(user, note, doc_id, other_id, status):
    doc = await db.load_document(doc_id)
    other = await db.load_document(other_id)
    require_publisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id])


def dynamic_call_c8(user, note, doc, checks, kind):
    checks[kind](user, doc)
    publish(doc)


def shadowed_check_c8(user, note, doc, hooks):
    require_publisher = hooks.lookup("publisher")
    require_publisher(user, doc)
    publish(doc)


def distinct_join_c8(user, note, doc, draft, use_draft):
    if use_draft:
        require_publisher(user, draft)
        target = draft
    else:
        require_publisher(user, doc)
        target = doc
    publish(target)


def sql_nonliteral_c8(user, note, doc, status, statement):
    require_publisher(user, doc)
    db.execute(statement, [status, doc.id])
