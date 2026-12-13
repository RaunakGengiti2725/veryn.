// Inert conformance input for static analysis only. Do not execute it.
package docflow.cases

import docflow.auth.AccessDeniedException
import docflow.auth.Check
import docflow.auth.Hooks
import docflow.auth.User
import docflow.auth.requirePublisher
import docflow.auth.{requirePublisher => mayPublish}
import docflow.store.Document
import docflow.store.db
import docflow.store.publish

def straight(user: User, doc: Document): Unit = {
    requirePublisher(user, doc)
    publish(doc)
}

def bothArms(user: User, doc: Document, urgent: Boolean): Unit = {
    if (urgent) {
        requirePublisher(user, doc)
    } else {
        requirePublisher(user, doc)
    }
    publish(doc)
}

def alias(user: User, doc: Document): Unit = {
    val target = doc
    requirePublisher(user, doc)
    publish(target)
}

def stableLoop(user: User, doc: Document, channels: List[String]): Unit = {
    requirePublisher(user, doc)
    for (channel <- channels) {
        publish(doc)
    }
}

def failureExits(user: User, doc: Document): Unit = {
    try {
        requirePublisher(user, doc)
    } catch {
        case denied: AccessDeniedException => return
    }
    publish(doc)
}

def importedCheck(user: User, doc: Document): Unit = {
    mayPublish(user, doc)
    publish(doc)
}

def sqlKey(user: User, doc: Document, status: String): Unit = {
    requirePublisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", List(status, doc.id))
}

def loaderEqual(user: User, docId: String, status: String): Unit = {
    val doc = db.loadDocument(docId)
    requirePublisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", List(status, docId))
}

def wrongResource(user: User, doc: Document, draft: Document): Unit = {
    requirePublisher(user, draft)
    publish(doc)
}

def wrongPrincipal(user: User, doc: Document, reviewer: User): Unit = {
    requirePublisher(reviewer, doc)
    publish(doc)
}

def oneArm(user: User, doc: Document, urgent: Boolean): Unit = {
    if (urgent) {
        requirePublisher(user, doc)
    }
    publish(doc)
}

def rebound(user: User, doc: Document, draft: Document): Unit = {
    var target = doc
    requirePublisher(user, target)
    target = draft
    publish(target)
}

def loopRebound(user: User, doc: Document, queue: List[Document]): Unit = {
    var target = doc
    requirePublisher(user, target)
    for (item <- queue) {
        publish(target)
        target = item
    }
}

def failureSwallowed(user: User, doc: Document): Unit = {
    try {
        requirePublisher(user, doc)
    } catch {
        // The failure is ignored and publishing continues.
        case _: AccessDeniedException => ()
    }
    publish(doc)
}

def sqlWrongKey(user: User, doc: Document, status: String, targetId: String): Unit = {
    requirePublisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", List(status, targetId))
}

def loaderOther(user: User, docId: String, otherId: String, status: String): Unit = {
    val doc = db.loadDocument(docId)
    val other = db.loadDocument(otherId)
    requirePublisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", List(status, other.id))
}

def dynamicCall(user: User, doc: Document, checks: Map[String, Check], kind: String): Unit = {
    checks(kind)(user, doc)
    publish(doc)
}

def shadowedCheck(user: User, doc: Document, hooks: Hooks): Unit = {
    val requirePublisher = hooks.lookup("publisher")
    requirePublisher(user, doc)
    publish(doc)
}

def distinctJoin(user: User, doc: Document, draft: Document, useDraft: Boolean): Unit = {
    var target: Document = null
    if (useDraft) {
        requirePublisher(user, draft)
        target = draft
    } else {
        requirePublisher(user, doc)
        target = doc
    }
    publish(target)
}

def sqlNonliteral(user: User, doc: Document, status: String, statement: String): Unit = {
    requirePublisher(user, doc)
    db.execute(statement, List(status, doc.id))
}
