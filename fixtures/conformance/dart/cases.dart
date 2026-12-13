// Inert conformance input for static analysis only. Do not execute it.
import 'package:docflow/auth.dart';
import 'package:docflow/auth.dart' as access;
import 'package:docflow/store.dart';

void straight(User user, Document doc) {
    requirePublisher(user, doc);
    publish(doc);
}

void bothArms(User user, Document doc, bool urgent) {
    if (urgent) {
        requirePublisher(user, doc);
    } else {
        requirePublisher(user, doc);
    }
    publish(doc);
}

void alias(User user, Document doc) {
    final target = doc;
    requirePublisher(user, doc);
    publish(target);
}

void stableLoop(User user, Document doc, List<String> channels) {
    requirePublisher(user, doc);
    for (final channel in channels) {
        publish(doc);
    }
}

void failureExits(User user, Document doc) {
    try {
        requirePublisher(user, doc);
    } on AccessDeniedException catch (denied) {
        return;
    }
    publish(doc);
}

void importedCheck(User user, Document doc) {
    access.requirePublisher(user, doc);
    publish(doc);
}

void sqlKey(User user, Document doc, String status) {
    requirePublisher(user, doc);
    db.execute(r"UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id]);
}

void loaderEqual(User user, String docId, String status) {
    final doc = db.loadDocument(docId);
    requirePublisher(user, doc);
    db.execute(r"UPDATE documents SET status = $1 WHERE id = $2", [status, docId]);
}

void wrongResource(User user, Document doc, Document draft) {
    requirePublisher(user, draft);
    publish(doc);
}

void wrongPrincipal(User user, Document doc, User reviewer) {
    requirePublisher(reviewer, doc);
    publish(doc);
}

void oneArm(User user, Document doc, bool urgent) {
    if (urgent) {
        requirePublisher(user, doc);
    }
    publish(doc);
}

void rebound(User user, Document doc, Document draft) {
    var target = doc;
    requirePublisher(user, target);
    target = draft;
    publish(target);
}

void loopRebound(User user, Document doc, List<Document> queue) {
    var target = doc;
    requirePublisher(user, target);
    for (final item in queue) {
        publish(target);
        target = item;
    }
}

void failureSwallowed(User user, Document doc) {
    try {
        requirePublisher(user, doc);
    } on AccessDeniedException catch (ignored) {
        // The failure is ignored and publishing continues.
    }
    publish(doc);
}

void sqlWrongKey(User user, Document doc, String status, String targetId) {
    requirePublisher(user, doc);
    db.execute(r"UPDATE documents SET status = $1 WHERE id = $2", [status, targetId]);
}

void loaderOther(User user, String docId, String otherId, String status) {
    final doc = db.loadDocument(docId);
    final other = db.loadDocument(otherId);
    requirePublisher(user, doc);
    db.execute(r"UPDATE documents SET status = $1 WHERE id = $2", [status, other.id]);
}

void dynamicCall(User user, Document doc, List<Check> checks, int kind) {
    checks[kind](user, doc);
    publish(doc);
}

void shadowedCheck(User user, Document doc, Hooks hooks) {
    final requirePublisher = hooks.lookup("publisher");
    requirePublisher(user, doc);
    publish(doc);
}

void distinctJoin(User user, Document doc, Document draft, bool useDraft) {
    final Document target;
    if (useDraft) {
        requirePublisher(user, draft);
        target = draft;
    } else {
        requirePublisher(user, doc);
        target = doc;
    }
    publish(target);
}

void sqlNonliteral(User user, Document doc, String status, String statement) {
    requirePublisher(user, doc);
    db.execute(statement, [status, doc.id]);
}
