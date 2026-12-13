// Inert conformance input for static analysis only. Do not execute it.
import Auth
import Store

func straight(user: User, doc: Document) throws {
    try requirePublisher(user, doc)
    publish(doc)
}

func bothArms(user: User, doc: Document, urgent: Bool) throws {
    if urgent {
        try requirePublisher(user, doc)
    } else {
        try requirePublisher(user, doc)
    }
    publish(doc)
}

func alias(user: User, doc: Document) throws {
    let target = doc
    try requirePublisher(user, doc)
    publish(target)
}

func stableLoop(user: User, doc: Document, channels: [String]) throws {
    try requirePublisher(user, doc)
    for _ in channels {
        publish(doc)
    }
}

func failureExits(user: User, doc: Document) {
    do {
        try requirePublisher(user, doc)
    } catch {
        return
    }
    publish(doc)
}

func importedCheck(user: User, doc: Document) throws {
    try Auth.requirePublisher(user, doc)
    publish(doc)
}

func sqlKey(user: User, doc: Document, status: String) throws {
    try requirePublisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id])
}

func loaderEqual(user: User, docId: String, status: String) throws {
    let doc = db.loadDocument(docId)
    try requirePublisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, docId])
}

func wrongResource(user: User, doc: Document, draft: Document) throws {
    try requirePublisher(user, draft)
    publish(doc)
}

func wrongPrincipal(user: User, doc: Document, reviewer: User) throws {
    try requirePublisher(reviewer, doc)
    publish(doc)
}

func oneArm(user: User, doc: Document, urgent: Bool) throws {
    if urgent {
        try requirePublisher(user, doc)
    }
    publish(doc)
}

func rebound(user: User, doc: Document, draft: Document) throws {
    var target = doc
    try requirePublisher(user, target)
    target = draft
    publish(target)
}

func loopRebound(user: User, doc: Document, queue: [Document]) throws {
    var target = doc
    try requirePublisher(user, target)
    for item in queue {
        publish(target)
        target = item
    }
}

func failureSwallowed(user: User, doc: Document) {
    try? requirePublisher(user, doc)
    publish(doc)
}

func sqlWrongKey(user: User, doc: Document, status: String, targetId: String) throws {
    try requirePublisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, targetId])
}

func loaderOther(user: User, docId: String, otherId: String, status: String) throws {
    let doc = db.loadDocument(docId)
    let other = db.loadDocument(otherId)
    try requirePublisher(user, doc)
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id])
}

func dynamicCall(user: User, doc: Document, checks: Checks, kind: String) throws {
    try (checks.lookup(kind))(user, doc)
    publish(doc)
}

func shadowedCheck(user: User, doc: Document, hooks: Hooks) throws {
    let requirePublisher = hooks.lookup("publisher")
    try requirePublisher(user, doc)
    publish(doc)
}

func distinctJoin(user: User, doc: Document, draft: Document, useDraft: Bool) throws {
    let target: Document
    if useDraft {
        try requirePublisher(user, draft)
        target = draft
    } else {
        try requirePublisher(user, doc)
        target = doc
    }
    publish(target)
}

func sqlNonliteral(user: User, doc: Document, status: String, statement: String) throws {
    try requirePublisher(user, doc)
    db.execute(statement, [status, doc.id])
}
