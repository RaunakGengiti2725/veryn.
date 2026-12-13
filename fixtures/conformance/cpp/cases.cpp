// Inert conformance input for static analysis only. Do not execute it.

#include "docflow/auth.h"
#include "docflow/store.h"

using docflow::auth::AccessDeniedException;
using docflow::auth::CheckTable;
using docflow::auth::Hooks;
using docflow::auth::User;
using docflow::auth::require_publisher;
using docflow::store::Channel;
using docflow::store::Channels;
using docflow::store::Document;
using docflow::store::DocumentQueue;
using docflow::store::db;
using docflow::store::publish;
namespace access = docflow::auth;

void straight(const User *user, const Document *doc) {
    require_publisher(user, doc);
    publish(doc);
}

void both_arms(const User *user, const Document *doc, bool urgent) {
    if (urgent) {
        require_publisher(user, doc);
    } else {
        require_publisher(user, doc);
    }
    publish(doc);
}

void alias(const User *user, const Document *doc) {
    const Document *target = doc;
    require_publisher(user, doc);
    publish(target);
}

void stable_loop(const User *user, const Document *doc, Channels channels) {
    require_publisher(user, doc);
    for (Channel channel : channels) {
        publish(doc);
    }
}

void failure_exits(const User *user, const Document *doc) {
    try {
        require_publisher(user, doc);
    } catch (const AccessDeniedException &denied) {
        return;
    }
    publish(doc);
}

void imported_check(const User *user, const Document *doc) {
    access::require_publisher(user, doc);
    publish(doc);
}

void sql_key(const User *user, const Document *doc, const char *status) {
    require_publisher(user, doc);
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", {status, doc->id});
}

void loader_equal(const User *user, const char *doc_id, const char *status) {
    const Document *doc = db.load_document(doc_id);
    require_publisher(user, doc);
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", {status, doc_id});
}

void wrong_resource(const User *user, const Document *doc, const Document *draft) {
    require_publisher(user, draft);
    publish(doc);
}

void wrong_principal(const User *user, const Document *doc, const User *reviewer) {
    require_publisher(reviewer, doc);
    publish(doc);
}

void one_arm(const User *user, const Document *doc, bool urgent) {
    if (urgent) {
        require_publisher(user, doc);
    }
    publish(doc);
}

void rebound(const User *user, const Document *doc, const Document *draft) {
    const Document *target = doc;
    require_publisher(user, target);
    target = draft;
    publish(target);
}

void loop_rebound(const User *user, const Document *doc, DocumentQueue queue) {
    const Document *target = doc;
    require_publisher(user, target);
    for (const Document *item : queue) {
        publish(target);
        target = item;
    }
}

void failure_swallowed(const User *user, const Document *doc) {
    try {
        require_publisher(user, doc);
    } catch (const AccessDeniedException &ignored) {
        // The failure is ignored and publishing continues.
    }
    publish(doc);
}

void sql_wrong_key(const User *user, const Document *doc, const char *status, const char *target_id) {
    require_publisher(user, doc);
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", {status, target_id});
}

void loader_other(const User *user, const char *doc_id, const char *other_id, const char *status) {
    const Document *doc = db.load_document(doc_id);
    const Document *other = db.load_document(other_id);
    require_publisher(user, doc);
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", {status, other->id});
}

void dynamic_call(const User *user, const Document *doc, const CheckTable &checks, const char *kind) {
    checks.at(kind)(user, doc);
    publish(doc);
}

void shadowed_check(const User *user, const Document *doc, const Hooks &hooks) {
    auto require_publisher = hooks.lookup("publisher");
    require_publisher(user, doc);
    publish(doc);
}

void distinct_join(const User *user, const Document *doc, const Document *draft, bool use_draft) {
    const Document *target;
    if (use_draft) {
        require_publisher(user, draft);
        target = draft;
    } else {
        require_publisher(user, doc);
        target = doc;
    }
    publish(target);
}

void sql_nonliteral(const User *user, const Document *doc, const char *status, const char *statement) {
    require_publisher(user, doc);
    db.execute(statement, {status, doc->id});
}
