// Inert conformance input for static analysis only. Do not execute it.
import { requirePublisher } from "./auth";
import { requirePublisher as ensurePublisher } from "./auth";
import type { Document, Hooks, User } from "./model";
import { db, publish } from "./store";

type Check = (user: User, doc: Document) => void;

export function straight(user: User, doc: Document): void {
  requirePublisher(user, doc);
  publish(doc);
}

export function bothArms(user: User, doc: Document, urgent: boolean): void {
  if (urgent) {
    requirePublisher(user, doc);
  } else {
    requirePublisher(user, doc);
  }
  publish(doc);
}

export function alias(user: User, doc: Document): void {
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

export function failureExits(user: User, doc: Document): void {
  try {
    requirePublisher(user, doc);
  } catch {
    return;
  }
  publish(doc);
}

export function importedCheck(user: User, doc: Document): void {
  ensurePublisher(user, doc);
  publish(doc);
}

export function sqlKey(user: User, doc: Document, status: string): void {
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id]);
}

export async function loaderEqual(user: User, docId: string, status: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, docId]);
}

export function wrongResource(user: User, doc: Document, draft: Document): void {
  requirePublisher(user, draft);
  publish(doc);
}

export function wrongPrincipal(user: User, doc: Document, reviewer: User): void {
  requirePublisher(reviewer, doc);
  publish(doc);
}

export function oneArm(user: User, doc: Document, urgent: boolean): void {
  if (urgent) {
    requirePublisher(user, doc);
  }
  publish(doc);
}

export function rebound(user: User, doc: Document, draft: Document): void {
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

export function failureSwallowed(user: User, doc: Document): void {
  try {
    requirePublisher(user, doc);
  } catch {
    // The failure is ignored and publishing continues.
  }
  publish(doc);
}

export function sqlWrongKey(user: User, doc: Document, status: string, targetId: string): void {
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, targetId]);
}

export async function loaderOther(user: User, docId: string, otherId: string, status: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  const other: Document = await db.loadDocument(otherId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id]);
}

export function dynamicCall(user: User, doc: Document, checks: Record<string, Check>, kind: string): void {
  checks[kind](user, doc);
  publish(doc);
}

export function shadowedCheck(user: User, doc: Document, hooks: Hooks): void {
  const requirePublisher: Check = hooks.lookup("publisher");
  requirePublisher(user, doc);
  publish(doc);
}

export function distinctJoin(user: User, doc: Document, draft: Document, useDraft: boolean): void {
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

export function sqlNonliteral(user: User, doc: Document, status: string, statement: string): void {
  requirePublisher(user, doc);
  db.execute(statement, [status, doc.id]);
}

// An inert view declaration. It is not a case and makes no calls.
export const draftBanner = <p className="draft-banner">Draft</p>;
