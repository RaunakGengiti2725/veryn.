// Inert conformance input for static analysis only. Do not execute it.
package com.example.docflow.publishing;

import static com.example.docflow.auth.Access.requirePublisher;
import static com.example.docflow.store.Store.db;
import static com.example.docflow.store.Store.publish;

import com.example.docflow.auth.Access;
import com.example.docflow.auth.AccessDeniedException;
import com.example.docflow.auth.Hooks;
import com.example.docflow.auth.PublisherCheck;
import com.example.docflow.auth.User;
import com.example.docflow.store.Document;
import java.util.List;

final class PublishingCases {
    static void straight(User user, Document doc) {
        requirePublisher(user, doc);
        publish(doc);
    }

    static void bothArms(User user, Document doc, boolean urgent) {
        if (urgent) {
            requirePublisher(user, doc);
        } else {
            requirePublisher(user, doc);
        }
        publish(doc);
    }

    static void alias(User user, Document doc) {
        Document target = doc;
        requirePublisher(user, doc);
        publish(target);
    }

    static void stableLoop(User user, Document doc, List<String> channels) {
        requirePublisher(user, doc);
        for (String channel : channels) {
            publish(doc);
        }
    }

    static void failureExits(User user, Document doc) {
        try {
            requirePublisher(user, doc);
        } catch (AccessDeniedException denied) {
            return;
        }
        publish(doc);
    }

    static void importedCheck(User user, Document doc) {
        Access.requirePublisher(user, doc);
        publish(doc);
    }

    static void sqlKey(User user, Document doc, String status) {
        requirePublisher(user, doc);
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", List.of(status, doc.id));
    }

    static void loaderEqual(User user, String docId, String status) {
        Document doc = db.loadDocument(docId);
        requirePublisher(user, doc);
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", List.of(status, docId));
    }

    static void wrongResource(User user, Document doc, Document draft) {
        requirePublisher(user, draft);
        publish(doc);
    }

    static void wrongPrincipal(User user, Document doc, User reviewer) {
        requirePublisher(reviewer, doc);
        publish(doc);
    }

    static void oneArm(User user, Document doc, boolean urgent) {
        if (urgent) {
            requirePublisher(user, doc);
        }
        publish(doc);
    }

    static void rebound(User user, Document doc, Document draft) {
        requirePublisher(user, doc);
        doc = draft;
        publish(doc);
    }

    static void loopRebound(User user, Document doc, List<Document> queue) {
        requirePublisher(user, doc);
        for (Document item : queue) {
            publish(doc);
            doc = item;
        }
    }

    static void failureSwallowed(User user, Document doc) {
        try {
            requirePublisher(user, doc);
        } catch (AccessDeniedException ignored) {
            // The failure is ignored and publishing continues.
        }
        publish(doc);
    }

    static void sqlWrongKey(User user, Document doc, String status, String targetId) {
        requirePublisher(user, doc);
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", List.of(status, targetId));
    }

    static void loaderOther(User user, String docId, String otherId, String status) {
        Document doc = db.loadDocument(docId);
        Document other = db.loadDocument(otherId);
        requirePublisher(user, doc);
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", List.of(status, other.id));
    }

    static void dynamicCall(User user, Document doc, String kind) throws ReflectiveOperationException {
        Access.class.getMethod(kind, User.class, Document.class).invoke(null, user, doc);
        publish(doc);
    }

    static void shadowedCheck(User user, Document doc, Hooks hooks) {
        PublisherCheck requirePublisher = hooks.lookup("publisher");
        requirePublisher.check(user, doc);
        publish(doc);
    }

    static void distinctJoin(User user, Document doc, Document draft, boolean useDraft) {
        Document target;
        if (useDraft) {
            requirePublisher(user, draft);
            target = draft;
        } else {
            requirePublisher(user, doc);
            target = doc;
        }
        publish(target);
    }

    static void sqlNonliteral(User user, Document doc, String status, String statement) {
        requirePublisher(user, doc);
        db.execute(statement, List.of(status, doc.id));
    }
}
