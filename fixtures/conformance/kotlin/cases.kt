// Inert conformance input for static analysis only. Do not execute it.
package docflow.cases

import docflow.auth.AccessDeniedException
import docflow.auth.Check
import docflow.auth.Hooks
import docflow.auth.User
import docflow.auth.requirePublisher
import docflow.auth.requirePublisher as mayPublish
import docflow.store.Document
import docflow.store.db
import docflow.store.publish

fun straight(user: User, doc: Document) {
    requirePublisher(user, doc)
    publish(doc)
}

fun bothArms(user: User, doc: Document, urgent: Boolean) {
    if (urgent) {
        requirePublisher(user, doc)
    } else {
        requirePublisher(user, doc)
    }
    publish(doc)
}

fun alias(user: User, doc: Document) {
    val target = doc
    requirePublisher(user, doc)
    publish(target)
}

fun stableLoop(user: User, doc: Document, channels: List<String>) {
    requirePublisher(user, doc)
    for (channel in channels) {
        publish(doc)
    }
}

fun failureExits(user: User, doc: Document) {
    try {
        requirePublisher(user, doc)
    } catch (denied: AccessDeniedException) {
        return
    }
    publish(doc)
}

fun importedCheck(user: User, doc: Document) {
    mayPublish(user, doc)
    publish(doc)
}

fun sqlKey(user: User, doc: Document, status: String) {
    requirePublisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", listOf(status, doc.id))
}

fun loaderEqual(user: User, docId: String, status: String) {
    val doc = db.loadDocument(docId)
    requirePublisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", listOf(status, docId))
}

fun wrongResource(user: User, doc: Document, draft: Document) {
    requirePublisher(user, draft)
    publish(doc)
}

fun wrongPrincipal(user: User, doc: Document, reviewer: User) {
    requirePublisher(reviewer, doc)
    publish(doc)
}

fun oneArm(user: User, doc: Document, urgent: Boolean) {
    if (urgent) {
        requirePublisher(user, doc)
    }
    publish(doc)
}

fun rebound(user: User, doc: Document, draft: Document) {
    var target = doc
    requirePublisher(user, target)
    target = draft
    publish(target)
}

fun loopRebound(user: User, doc: Document, queue: List<Document>) {
    var target = doc
    requirePublisher(user, target)
    for (item in queue) {
        publish(target)
        target = item
    }
}

fun failureSwallowed(user: User, doc: Document) {
    try {
        requirePublisher(user, doc)
    } catch (ignored: AccessDeniedException) {
        // The failure is ignored and publishing continues.
    }
    publish(doc)
}

fun sqlWrongKey(user: User, doc: Document, status: String, targetId: String) {
    requirePublisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", listOf(status, targetId))
}

fun loaderOther(user: User, docId: String, otherId: String, status: String) {
    val doc = db.loadDocument(docId)
    val other = db.loadDocument(otherId)
    requirePublisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", listOf(status, other.id))
}

fun dynamicCall(user: User, doc: Document, checks: Map<String, Check>, kind: String) {
    checks.getValue(kind)(user, doc)
    publish(doc)
}

fun shadowedCheck(user: User, doc: Document, hooks: Hooks) {
    val requirePublisher = hooks.lookup("publisher")
    requirePublisher(user, doc)
    publish(doc)
}

fun distinctJoin(user: User, doc: Document, draft: Document, useDraft: Boolean) {
    val target: Document
    if (useDraft) {
        requirePublisher(user, draft)
        target = draft
    } else {
        requirePublisher(user, doc)
        target = doc
    }
    publish(target)
}

fun sqlNonliteral(user: User, doc: Document, status: String, statement: String) {
    requirePublisher(user, doc)
    db.execute(statement, listOf(status, doc.id))
}
