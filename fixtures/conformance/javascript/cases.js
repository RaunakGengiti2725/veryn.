// Inert conformance input for static analysis only. Do not execute it.
import { requirePublisher } from "./auth.js";
import { requirePublisher as ensurePublisher } from "./auth.js";
import { db, publish } from "./store.js";

export async function straight(user, docId) {
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  publish(doc);
}

export async function bothArms(user, docId, urgent) {
  const doc = await db.loadDocument(docId);
  if (urgent) {
    requirePublisher(user, doc);
  } else {
    requirePublisher(user, doc);
  }
  publish(doc);
}

export async function alias(user, docId) {
  const doc = await db.loadDocument(docId);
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

export async function failureExits(user, docId) {
  const doc = await db.loadDocument(docId);
  try {
    requirePublisher(user, doc);
  } catch {
    return;
  }
  publish(doc);
}

export async function importedCheck(user, docId) {
  const doc = await db.loadDocument(docId);
  ensurePublisher(user, doc);
  publish(doc);
}

export async function sqlKey(user, docId, status) {
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id]);
}

export async function loaderEqual(user, docId, status) {
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, docId]);
}

export async function wrongResource(user, docId, draftId) {
  const draft = await db.loadDocument(draftId);
  const doc = await db.loadDocument(docId);
  requirePublisher(user, draft);
  publish(doc);
}

export async function wrongPrincipal(user, docId, reviewer) {
  const doc = await db.loadDocument(docId);
  requirePublisher(reviewer, doc);
  publish(doc);
}

export async function oneArm(user, docId, urgent) {
  const doc = await db.loadDocument(docId);
  if (urgent) {
    requirePublisher(user, doc);
  }
  publish(doc);
}

export async function rebound(user, docId, draftId) {
  const draft = await db.loadDocument(draftId);
  let doc = await db.loadDocument(docId);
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

export async function failureSwallowed(user, docId) {
  const doc = await db.loadDocument(docId);
  try {
    requirePublisher(user, doc);
  } catch {
    // The failure is ignored and publishing continues.
  }
  publish(doc);
}

export async function sqlWrongKey(user, docId, status, targetId) {
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, targetId]);
}

export async function loaderOther(user, docId, otherId, status) {
  const doc = await db.loadDocument(docId);
  const other = await db.loadDocument(otherId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id]);
}

export async function dynamicCall(user, docId, checks, kind) {
  const doc = await db.loadDocument(docId);
  checks[kind](user, doc);
  publish(doc);
}

export async function shadowedCheck(user, docId, hooks) {
  const doc = await db.loadDocument(docId);
  const requirePublisher = hooks.lookup("publisher");
  requirePublisher(user, doc);
  publish(doc);
}

export async function distinctJoin(user, docId, draftId, useDraft) {
  const draft = await db.loadDocument(draftId);
  const doc = await db.loadDocument(docId);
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

export async function sqlNonliteral(user, docId, status, statement) {
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute(statement, [status, doc.id]);
}
