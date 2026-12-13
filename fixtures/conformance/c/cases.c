// Inert conformance input for static analysis only. Do not execute it.

#include "docflow/auth.h"
#include "docflow/db.h"
#include "docflow/store.h"

int straight(const User *user, const Document *doc) {
    if (require_publisher(user, doc) != 0) {
        return -1;
    }
    return publish(doc);
}

int both_arms(const User *user, const Document *doc, bool urgent) {
    if (urgent) {
        if (require_publisher(user, doc) != 0) {
            return -1;
        }
    } else {
        if (require_publisher(user, doc) != 0) {
            return -1;
        }
    }
    return publish(doc);
}

int alias(const User *user, const Document *doc) {
    const Document *target = doc;
    if (require_publisher(user, doc) != 0) {
        return -1;
    }
    return publish(target);
}

int stable_loop(const User *user, const Document *doc, const char *const *channels, size_t channel_count) {
    if (require_publisher(user, doc) != 0) {
        return -1;
    }
    for (size_t i = 0; i < channel_count; i++) {
        if (publish(doc) != 0) {
            return -1;
        }
    }
    return 0;
}

int failure_exits(const User *user, const Document *doc) {
    int err = require_publisher(user, doc);
    if (err != 0) {
        return 0;
    }
    return publish(doc);
}

int imported_check(const User *user, const Document *doc) {
    if (require_publisher(user, doc) != 0) {
        return -1;
    }
    return publish(doc);
}

int sql_key(const User *user, const Document *doc, const char *status) {
    if (require_publisher(user, doc) != 0) {
        return -1;
    }
    return execute("UPDATE documents SET status = $1 WHERE id = $2", (const char *[]){status, doc->id});
}

int loader_equal(const User *user, const char *doc_id, const char *status) {
    const Document *doc = db_load_document(doc_id);
    if (doc == NULL) {
        return -1;
    }
    if (require_publisher(user, doc) != 0) {
        return -1;
    }
    return execute("UPDATE documents SET status = $1 WHERE id = $2", (const char *[]){status, doc_id});
}

int wrong_resource(const User *user, const Document *doc, const Document *draft) {
    if (require_publisher(user, draft) != 0) {
        return -1;
    }
    return publish(doc);
}

int wrong_principal(const User *user, const Document *doc, const User *reviewer) {
    if (require_publisher(reviewer, doc) != 0) {
        return -1;
    }
    return publish(doc);
}

int one_arm(const User *user, const Document *doc, bool urgent) {
    if (urgent) {
        if (require_publisher(user, doc) != 0) {
            return -1;
        }
    }
    return publish(doc);
}

int rebound(const User *user, const Document *doc, const Document *draft) {
    if (require_publisher(user, doc) != 0) {
        return -1;
    }
    doc = draft;
    return publish(doc);
}

int loop_rebound(const User *user, const Document *doc, const Document *const *queue, size_t queue_count) {
    if (require_publisher(user, doc) != 0) {
        return -1;
    }
    for (size_t i = 0; i < queue_count; i++) {
        if (publish(doc) != 0) {
            return -1;
        }
        doc = queue[i];
    }
    return 0;
}

int failure_swallowed(const User *user, const Document *doc) {
    if (require_publisher(user, doc) != 0) {
        // The failure is ignored and publishing continues.
    }
    return publish(doc);
}

int sql_wrong_key(const User *user, const Document *doc, const char *status, const char *target_id) {
    if (require_publisher(user, doc) != 0) {
        return -1;
    }
    return execute("UPDATE documents SET status = $1 WHERE id = $2", (const char *[]){status, target_id});
}

int loader_other(const User *user, const char *doc_id, const char *other_id, const char *status) {
    const Document *doc = db_load_document(doc_id);
    if (doc == NULL) {
        return -1;
    }
    const Document *other = db_load_document(other_id);
    if (other == NULL) {
        return -1;
    }
    if (require_publisher(user, doc) != 0) {
        return -1;
    }
    return execute("UPDATE documents SET status = $1 WHERE id = $2", (const char *[]){status, other->id});
}

int dynamic_call(const User *user, const Document *doc, const check_fn *checks, size_t kind) {
    if (checks[kind](user, doc) != 0) {
        return -1;
    }
    return publish(doc);
}

int shadowed_check(const User *user, const Document *doc, const Hooks *hooks) {
    check_fn require_publisher = hooks_lookup(hooks, "publisher");
    if (require_publisher(user, doc) != 0) {
        return -1;
    }
    return publish(doc);
}

int distinct_join(const User *user, const Document *doc, const Document *draft, bool use_draft) {
    const Document *target;
    if (use_draft) {
        if (require_publisher(user, draft) != 0) {
            return -1;
        }
        target = draft;
    } else {
        if (require_publisher(user, doc) != 0) {
            return -1;
        }
        target = doc;
    }
    return publish(target);
}

int sql_nonliteral(const User *user, const Document *doc, const char *status, const char *statement) {
    if (require_publisher(user, doc) != 0) {
        return -1;
    }
    return execute(statement, (const char *[]){status, doc->id});
}
