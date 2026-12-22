// Inert conformance input for static analysis only. Do not execute it.
import { requirePublisher } from "./auth";
import { requirePublisher as ensurePublisher } from "./auth";
import type { Document, Hooks, User } from "./model";
import { db, publish } from "./store";

type Check = (user: User, doc: Document) => void;

export async function straight(user: User, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  publish(doc);
}

export async function bothArms(user: User, docId: string, urgent: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  if (urgent) {
    requirePublisher(user, doc);
  } else {
    requirePublisher(user, doc);
  }
  publish(doc);
}

export async function alias(user: User, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  const target: Document = doc;
  requirePublisher(user, doc);
  publish(target);
}

export function stableLoop(user: User, doc: Document, channels: readonly string[]): void {
  requirePublisher(user, doc);
  for (const _channel of channels) {
    publish(doc);
  }
}

export async function failureExits(user: User, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  try {
    requirePublisher(user, doc);
  } catch {
    return;
  }
  publish(doc);
}

export async function importedCheck(user: User, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  ensurePublisher(user, doc);
  publish(doc);
}

export async function sqlKey(user: User, docId: string, status: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id]);
}

export async function loaderEqual(user: User, docId: string, status: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, docId]);
}

export async function wrongResource(user: User, docId: string, draftId: string): Promise<void> {
  const draft: Document = await db.loadDocument(draftId);
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, draft);
  publish(doc);
}

export async function wrongPrincipal(user: User, docId: string, reviewer: User): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(reviewer, doc);
  publish(doc);
}

export async function oneArm(user: User, docId: string, urgent: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  if (urgent) {
    requirePublisher(user, doc);
  }
  publish(doc);
}

export async function rebound(user: User, docId: string, draftId: string): Promise<void> {
  const draft: Document = await db.loadDocument(draftId);
  let doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  doc = draft;
  publish(doc);
}

export function loopRebound(user: User, doc: Document, queue: readonly Document[]): void {
  requirePublisher(user, doc);
  for (const item of queue) {
    publish(doc);
    doc = item;
  }
}

export async function failureSwallowed(user: User, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  try {
    requirePublisher(user, doc);
  } catch {
    // The failure is ignored and publishing continues.
  }
  publish(doc);
}

export async function sqlWrongKey(user: User, docId: string, status: string, targetId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, targetId]);
}

export async function loaderOther(user: User, docId: string, otherId: string, status: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  const other: Document = await db.loadDocument(otherId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id]);
}

export async function dynamicCall(user: User, docId: string, checks: Record<string, Check>, kind: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  checks[kind](user, doc);
  publish(doc);
}

export async function shadowedCheck(user: User, docId: string, hooks: Hooks): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  const requirePublisher: Check = hooks.lookup("publisher");
  requirePublisher(user, doc);
  publish(doc);
}

export async function distinctJoin(user: User, docId: string, draftId: string, useDraft: boolean): Promise<void> {
  const draft: Document = await db.loadDocument(draftId);
  const doc: Document = await db.loadDocument(docId);
  let target: Document;
  if (useDraft) {
    requirePublisher(user, draft);
    target = draft;
  } else {
    requirePublisher(user, doc);
    target = doc;
  }
  publish(target);
}

export async function sqlNonliteral(user: User, docId: string, status: string, statement: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute(statement, [status, doc.id]);
}

// An inert view declaration. It is not a case and makes no calls.
export const draftBanner = <p className="draft-banner">Draft</p>;
