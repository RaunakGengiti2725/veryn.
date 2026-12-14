// Inert conformance input for static analysis only. Do not execute it.
import { requirePublisher } from "./auth.js";
import { requirePublisher as ensurePublisher } from "./auth.js";
import { db, publish } from "./store.js";

export function straight(user, doc) {
  requirePublisher(user, doc);
  publish(doc);
}

export function bothArms(user, doc, urgent) {
  if (urgent) {
    requirePublisher(user, doc);
  } else {
    requirePublisher(user, doc);
  }
  publish(doc);
}

export function alias(user, doc) {
  const target = doc;
  requirePublisher(user, doc);
  publish(target);
}

export function stableLoop(user, doc, channels) {
  requirePublisher(user, doc);
  for (const _channel of channels) {
    publish(doc);
  }
}

export function failureExits(user, doc) {
  try {
    requirePublisher(user, doc);
  } catch {
    return;
  }
  publish(doc);
}

export function importedCheck(user, doc) {
  ensurePublisher(user, doc);
  publish(doc);
}

export function sqlKey(user, doc, status) {
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id]);
}

export async function loaderEqual(user, docId, status) {
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, docId]);
}

export function wrongResource(user, doc, draft) {
  requirePublisher(user, draft);
  publish(doc);
}

export function wrongPrincipal(user, doc, reviewer) {
  requirePublisher(reviewer, doc);
  publish(doc);
}

export function oneArm(user, doc, urgent) {
  if (urgent) {
    requirePublisher(user, doc);
  }
  publish(doc);
}

export function rebound(user, doc, draft) {
  requirePublisher(user, doc);
  doc = draft;
  publish(doc);
}

export function loopRebound(user, doc, queue) {
  requirePublisher(user, doc);
  for (const item of queue) {
    publish(doc);
    doc = item;
  }
}

export function failureSwallowed(user, doc) {
  try {
    requirePublisher(user, doc);
  } catch {
    // The failure is ignored and publishing continues.
  }
  publish(doc);
}

export function sqlWrongKey(user, doc, status, targetId) {
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, targetId]);
}

export async function loaderOther(user, docId, otherId, status) {
  const doc = await db.loadDocument(docId);
  const other = await db.loadDocument(otherId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id]);
}

export function dynamicCall(user, doc, checks, kind) {
  checks[kind](user, doc);
  publish(doc);
}

export function shadowedCheck(user, doc, hooks) {
  const requirePublisher = hooks.lookup("publisher");
  requirePublisher(user, doc);
  publish(doc);
}

export function distinctJoin(user, doc, draft, useDraft) {
  let target;
  if (useDraft) {
    requirePublisher(user, draft);
    target = draft;
  } else {
    requirePublisher(user, doc);
    target = doc;
  }
  publish(target);
}

export function sqlNonliteral(user, doc, status, statement) {
  requirePublisher(user, doc);
  db.execute(statement, [status, doc.id]);
}
