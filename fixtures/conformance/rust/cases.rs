// Inert conformance input for static analysis only. Do not execute it.
use crate::auth::require_publisher as may_publish;
use crate::auth::{require_publisher, AccessDenied, Checks, Hooks, User};
use crate::store::{db, publish, Document, PUBLISHED};

pub fn straight(user: &User, doc: &Document) -> Result<(), AccessDenied> {
    require_publisher(user, doc)?;
    publish(doc);
    PUBLISHED
}

pub fn both_arms(user: &User, doc: &Document, urgent: bool) -> Result<(), AccessDenied> {
    if urgent {
        require_publisher(user, doc)?;
    } else {
        require_publisher(user, doc)?;
    }
    publish(doc);
    PUBLISHED
}

pub fn alias(user: &User, doc: &Document) -> Result<(), AccessDenied> {
    let target = doc;
    require_publisher(user, doc)?;
    publish(target);
    PUBLISHED
}

pub fn stable_loop(user: &User, doc: &Document, channels: &[String]) -> Result<(), AccessDenied> {
    require_publisher(user, doc)?;
    for _channel in channels {
        publish(doc);
    }
    PUBLISHED
}

pub fn failure_exits(user: &User, doc: &Document) -> Result<(), AccessDenied> {
    require_publisher(user, doc)?;
    publish(doc);
    PUBLISHED
}

pub fn imported_check(user: &User, doc: &Document) -> Result<(), AccessDenied> {
    may_publish(user, doc)?;
    publish(doc);
    PUBLISHED
}

pub fn sql_key(user: &User, doc: &Document, status: &str) -> Result<(), AccessDenied> {
    require_publisher(user, doc)?;
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", &[&status, &doc.id]);
    PUBLISHED
}

pub fn loader_equal(user: &User, doc_id: &str, status: &str) -> Result<(), AccessDenied> {
    let doc = db.load_document(doc_id);
    require_publisher(user, &doc)?;
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", &[&status, &doc_id]);
    PUBLISHED
}

pub fn wrong_resource(user: &User, doc: &Document, draft: &Document) -> Result<(), AccessDenied> {
    require_publisher(user, draft)?;
    publish(doc);
    PUBLISHED
}

pub fn wrong_principal(user: &User, doc: &Document, reviewer: &User) -> Result<(), AccessDenied> {
    require_publisher(reviewer, doc)?;
    publish(doc);
    PUBLISHED
}

pub fn one_arm(user: &User, doc: &Document, urgent: bool) -> Result<(), AccessDenied> {
    if urgent {
        require_publisher(user, doc)?;
    }
    publish(doc);
    PUBLISHED
}

pub fn rebound(user: &User, mut doc: &Document, draft: &Document) -> Result<(), AccessDenied> {
    require_publisher(user, doc)?;
    doc = draft;
    publish(doc);
    PUBLISHED
}

pub fn loop_rebound(user: &User, mut doc: &Document, queue: &[Document]) -> Result<(), AccessDenied> {
    require_publisher(user, doc)?;
    for item in queue {
        publish(doc);
        doc = item;
    }
    PUBLISHED
}

pub fn failure_swallowed(user: &User, doc: &Document) -> Result<(), AccessDenied> {
    let _ = require_publisher(user, doc);
    publish(doc);
    PUBLISHED
}

pub fn sql_wrong_key(user: &User, doc: &Document, status: &str, target_id: &str) -> Result<(), AccessDenied> {
    require_publisher(user, doc)?;
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", &[&status, &target_id]);
    PUBLISHED
}

pub fn loader_other(user: &User, doc_id: &str, other_id: &str, status: &str) -> Result<(), AccessDenied> {
    let doc = db.load_document(doc_id);
    let other = db.load_document(other_id);
    require_publisher(user, &doc)?;
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", &[&status, &other.id]);
    PUBLISHED
}

pub fn dynamic_call(user: &User, doc: &Document, checks: &Checks, kind: &str) -> Result<(), AccessDenied> {
    checks[kind](user, doc)?;
    publish(doc);
    PUBLISHED
}

pub fn shadowed_check(user: &User, doc: &Document, hooks: &Hooks) -> Result<(), AccessDenied> {
    let require_publisher = hooks.lookup("publisher");
    require_publisher(user, doc)?;
    publish(doc);
    PUBLISHED
}

pub fn distinct_join(user: &User, doc: &Document, draft: &Document, use_draft: bool) -> Result<(), AccessDenied> {
    let target;
    if use_draft {
        require_publisher(user, draft)?;
        target = draft;
    } else {
        require_publisher(user, doc)?;
        target = doc;
    }
    publish(target);
    PUBLISHED
}

pub fn sql_nonliteral(user: &User, doc: &Document, status: &str, statement: &str) -> Result<(), AccessDenied> {
    require_publisher(user, doc)?;
    db.execute(statement, &[&status, &doc.id]);
    PUBLISHED
}
