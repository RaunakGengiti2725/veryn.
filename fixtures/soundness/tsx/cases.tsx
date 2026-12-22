// Inert conformance input for static analysis only. Do not execute it.
import { requirePublisher } from "./auth";
import { requirePublisher as ensurePublisher } from "./auth";
import type { Document, Hooks, User } from "./model";
import { db, publish } from "./store";

type Check = (user: User, doc: Document) => void;

export async function straightC0(user: User, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  publish(doc);
}

export async function bothArmsC0(user: User, docId: string, urgent: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  if (urgent) {
    requirePublisher(user, doc);
  } else {
    requirePublisher(user, doc);
  }
  publish(doc);
}

export async function aliasC0(user: User, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  const target: Document = doc;
  requirePublisher(user, doc);
  publish(target);
}

export function stableLoopC0(user: User, doc: Document, channels: readonly string[]): void {
  requirePublisher(user, doc);
  for (const _channel of channels) {
    publish(doc);
  }
}

export async function failureExitsC0(user: User, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  try {
    requirePublisher(user, doc);
  } catch {
    return;
  }
  publish(doc);
}

export async function importedCheckC0(user: User, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  ensurePublisher(user, doc);
  publish(doc);
}

export async function sqlKeyC0(user: User, docId: string, status: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id]);
}

export async function loaderEqualC0(user: User, docId: string, status: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, docId]);
}

export async function wrongResourceC0(user: User, docId: string, draftId: string): Promise<void> {
  const draft: Document = await db.loadDocument(draftId);
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, draft);
  publish(doc);
}

export async function wrongPrincipalC0(user: User, docId: string, reviewer: User): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(reviewer, doc);
  publish(doc);
}

export async function oneArmC0(user: User, docId: string, urgent: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  if (urgent) {
    requirePublisher(user, doc);
  }
  publish(doc);
}

export async function reboundC0(user: User, docId: string, draftId: string): Promise<void> {
  const draft: Document = await db.loadDocument(draftId);
  let doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  doc = draft;
  publish(doc);
}

export function loopReboundC0(user: User, doc: Document, queue: readonly Document[]): void {
  requirePublisher(user, doc);
  for (const item of queue) {
    publish(doc);
    doc = item;
  }
}

export async function failureSwallowedC0(user: User, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  try {
    requirePublisher(user, doc);
  } catch {
    // The failure is ignored and publishing continues.
  }
  publish(doc);
}

export async function sqlWrongKeyC0(user: User, docId: string, status: string, targetId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, targetId]);
}

export async function loaderOtherC0(user: User, docId: string, otherId: string, status: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  const other: Document = await db.loadDocument(otherId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id]);
}

export async function dynamicCallC0(user: User, docId: string, checks: Record<string, Check>, kind: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  checks[kind](user, doc);
  publish(doc);
}

export async function shadowedCheckC0(user: User, docId: string, hooks: Hooks): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  const requirePublisher: Check = hooks.lookup("publisher");
  requirePublisher(user, doc);
  publish(doc);
}

export async function distinctJoinC0(user: User, docId: string, draftId: string, useDraft: boolean): Promise<void> {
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

export async function sqlNonliteralC0(user: User, docId: string, status: string, statement: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute(statement, [status, doc.id]);
}

export async function straightC1(user: User, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  {
    requirePublisher(user, doc);
    publish(doc);
  }
}

export async function bothArmsC1(user: User, docId: string, urgent: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  {
    if (urgent) {
      requirePublisher(user, doc);
    } else {
      requirePublisher(user, doc);
    }
    publish(doc);
  }
}

export async function aliasC1(user: User, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  {
    const target: Document = doc;
    requirePublisher(user, doc);
    publish(target);
  }
}

export function stableLoopC1(user: User, doc: Document, channels: readonly string[]): void {
  {
    requirePublisher(user, doc);
    for (const _channel of channels) {
      publish(doc);
    }
  }
}

export async function failureExitsC1(user: User, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  {
    try {
      requirePublisher(user, doc);
    } catch {
      return;
    }
    publish(doc);
  }
}

export async function importedCheckC1(user: User, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  {
    ensurePublisher(user, doc);
    publish(doc);
  }
}

export async function sqlKeyC1(user: User, docId: string, status: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  {
    requirePublisher(user, doc);
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id]);
  }
}

export async function loaderEqualC1(user: User, docId: string, status: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  {
    requirePublisher(user, doc);
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, docId]);
  }
}

export async function wrongResourceC1(user: User, docId: string, draftId: string): Promise<void> {
  const draft: Document = await db.loadDocument(draftId);
  const doc: Document = await db.loadDocument(docId);
  {
    requirePublisher(user, draft);
    publish(doc);
  }
}

export async function wrongPrincipalC1(user: User, docId: string, reviewer: User): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  {
    requirePublisher(reviewer, doc);
    publish(doc);
  }
}

export async function oneArmC1(user: User, docId: string, urgent: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  {
    if (urgent) {
      requirePublisher(user, doc);
    }
    publish(doc);
  }
}

export async function reboundC1(user: User, docId: string, draftId: string): Promise<void> {
  const draft: Document = await db.loadDocument(draftId);
  let doc: Document = await db.loadDocument(docId);
  {
    requirePublisher(user, doc);
    doc = draft;
    publish(doc);
  }
}

export function loopReboundC1(user: User, doc: Document, queue: readonly Document[]): void {
  {
    requirePublisher(user, doc);
    for (const item of queue) {
      publish(doc);
      doc = item;
    }
  }
}

export async function failureSwallowedC1(user: User, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  {
    try {
      requirePublisher(user, doc);
    } catch {
      // The failure is ignored and publishing continues.
    }
    publish(doc);
  }
}

export async function sqlWrongKeyC1(user: User, docId: string, status: string, targetId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  {
    requirePublisher(user, doc);
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, targetId]);
  }
}

export async function loaderOtherC1(user: User, docId: string, otherId: string, status: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  const other: Document = await db.loadDocument(otherId);
  {
    requirePublisher(user, doc);
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id]);
  }
}

export async function dynamicCallC1(user: User, docId: string, checks: Record<string, Check>, kind: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  {
    checks[kind](user, doc);
    publish(doc);
  }
}

export async function shadowedCheckC1(user: User, docId: string, hooks: Hooks): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  {
    const requirePublisher: Check = hooks.lookup("publisher");
    requirePublisher(user, doc);
    publish(doc);
  }
}

export async function distinctJoinC1(user: User, docId: string, draftId: string, useDraft: boolean): Promise<void> {
  const draft: Document = await db.loadDocument(draftId);
  const doc: Document = await db.loadDocument(docId);
  {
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
}

export async function sqlNonliteralC1(user: User, docId: string, status: string, statement: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  {
    requirePublisher(user, doc);
    db.execute(statement, [status, doc.id]);
  }
}

export async function straightC2(user: User, docId: string, flag: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  if (flag) {
    requirePublisher(user, doc);
    publish(doc);
  }
}

export async function bothArmsC2(user: User, docId: string, urgent: boolean, flag: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  if (flag) {
    if (urgent) {
      requirePublisher(user, doc);
    } else {
      requirePublisher(user, doc);
    }
    publish(doc);
  }
}

export async function aliasC2(user: User, docId: string, flag: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  if (flag) {
    const target: Document = doc;
    requirePublisher(user, doc);
    publish(target);
  }
}

export function stableLoopC2(user: User, doc: Document, channels: readonly string[], flag: boolean): void {
  if (flag) {
    requirePublisher(user, doc);
    for (const _channel of channels) {
      publish(doc);
    }
  }
}

export async function failureExitsC2(user: User, docId: string, flag: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  if (flag) {
    try {
      requirePublisher(user, doc);
    } catch {
      return;
    }
    publish(doc);
  }
}

export async function importedCheckC2(user: User, docId: string, flag: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  if (flag) {
    ensurePublisher(user, doc);
    publish(doc);
  }
}

export async function sqlKeyC2(user: User, docId: string, status: string, flag: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  if (flag) {
    requirePublisher(user, doc);
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id]);
  }
}

export async function loaderEqualC2(user: User, docId: string, status: string, flag: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  if (flag) {
    requirePublisher(user, doc);
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, docId]);
  }
}

export async function wrongResourceC2(user: User, docId: string, draftId: string, flag: boolean): Promise<void> {
  const draft: Document = await db.loadDocument(draftId);
  const doc: Document = await db.loadDocument(docId);
  if (flag) {
    requirePublisher(user, draft);
    publish(doc);
  }
}

export async function wrongPrincipalC2(user: User, docId: string, reviewer: User, flag: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  if (flag) {
    requirePublisher(reviewer, doc);
    publish(doc);
  }
}

export async function oneArmC2(user: User, docId: string, urgent: boolean, flag: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  if (flag) {
    if (urgent) {
      requirePublisher(user, doc);
    }
    publish(doc);
  }
}

export async function reboundC2(user: User, docId: string, draftId: string, flag: boolean): Promise<void> {
  const draft: Document = await db.loadDocument(draftId);
  let doc: Document = await db.loadDocument(docId);
  if (flag) {
    requirePublisher(user, doc);
    doc = draft;
    publish(doc);
  }
}

export function loopReboundC2(user: User, doc: Document, queue: readonly Document[], flag: boolean): void {
  if (flag) {
    requirePublisher(user, doc);
    for (const item of queue) {
      publish(doc);
      doc = item;
    }
  }
}

export async function failureSwallowedC2(user: User, docId: string, flag: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  if (flag) {
    try {
      requirePublisher(user, doc);
    } catch {
      // The failure is ignored and publishing continues.
    }
    publish(doc);
  }
}

export async function sqlWrongKeyC2(user: User, docId: string, status: string, targetId: string, flag: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  if (flag) {
    requirePublisher(user, doc);
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, targetId]);
  }
}

export async function loaderOtherC2(user: User, docId: string, otherId: string, status: string, flag: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  const other: Document = await db.loadDocument(otherId);
  if (flag) {
    requirePublisher(user, doc);
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id]);
  }
}

export async function dynamicCallC2(user: User, docId: string, checks: Record<string, Check>, kind: string, flag: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  if (flag) {
    checks[kind](user, doc);
    publish(doc);
  }
}

export async function shadowedCheckC2(user: User, docId: string, hooks: Hooks, flag: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  if (flag) {
    const requirePublisher: Check = hooks.lookup("publisher");
    requirePublisher(user, doc);
    publish(doc);
  }
}

export async function distinctJoinC2(user: User, docId: string, draftId: string, useDraft: boolean, flag: boolean): Promise<void> {
  const draft: Document = await db.loadDocument(draftId);
  const doc: Document = await db.loadDocument(docId);
  if (flag) {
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
}

export async function sqlNonliteralC2(user: User, docId: string, status: string, statement: string, flag: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  if (flag) {
    requirePublisher(user, doc);
    db.execute(statement, [status, doc.id]);
  }
}

export async function straightC3(user: User, docId: string, skip: boolean): Promise<void> {
  if (skip) {
    return;
  }
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  publish(doc);
}

export async function bothArmsC3(user: User, docId: string, urgent: boolean, skip: boolean): Promise<void> {
  if (skip) {
    return;
  }
  const doc: Document = await db.loadDocument(docId);
  if (urgent) {
    requirePublisher(user, doc);
  } else {
    requirePublisher(user, doc);
  }
  publish(doc);
}

export async function aliasC3(user: User, docId: string, skip: boolean): Promise<void> {
  if (skip) {
    return;
  }
  const doc: Document = await db.loadDocument(docId);
  const target: Document = doc;
  requirePublisher(user, doc);
  publish(target);
}

export function stableLoopC3(user: User, doc: Document, channels: readonly string[], skip: boolean): void {
  if (skip) {
    return;
  }
  requirePublisher(user, doc);
  for (const _channel of channels) {
    publish(doc);
  }
}

export async function failureExitsC3(user: User, docId: string, skip: boolean): Promise<void> {
  if (skip) {
    return;
  }
  const doc: Document = await db.loadDocument(docId);
  try {
    requirePublisher(user, doc);
  } catch {
    return;
  }
  publish(doc);
}

export async function importedCheckC3(user: User, docId: string, skip: boolean): Promise<void> {
  if (skip) {
    return;
  }
  const doc: Document = await db.loadDocument(docId);
  ensurePublisher(user, doc);
  publish(doc);
}

export async function sqlKeyC3(user: User, docId: string, status: string, skip: boolean): Promise<void> {
  if (skip) {
    return;
  }
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id]);
}

export async function loaderEqualC3(user: User, docId: string, status: string, skip: boolean): Promise<void> {
  if (skip) {
    return;
  }
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, docId]);
}

export async function wrongResourceC3(user: User, docId: string, draftId: string, skip: boolean): Promise<void> {
  if (skip) {
    return;
  }
  const draft: Document = await db.loadDocument(draftId);
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, draft);
  publish(doc);
}

export async function wrongPrincipalC3(user: User, docId: string, reviewer: User, skip: boolean): Promise<void> {
  if (skip) {
    return;
  }
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(reviewer, doc);
  publish(doc);
}

export async function oneArmC3(user: User, docId: string, urgent: boolean, skip: boolean): Promise<void> {
  if (skip) {
    return;
  }
  const doc: Document = await db.loadDocument(docId);
  if (urgent) {
    requirePublisher(user, doc);
  }
  publish(doc);
}

export async function reboundC3(user: User, docId: string, draftId: string, skip: boolean): Promise<void> {
  if (skip) {
    return;
  }
  const draft: Document = await db.loadDocument(draftId);
  let doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  doc = draft;
  publish(doc);
}

export function loopReboundC3(user: User, doc: Document, queue: readonly Document[], skip: boolean): void {
  if (skip) {
    return;
  }
  requirePublisher(user, doc);
  for (const item of queue) {
    publish(doc);
    doc = item;
  }
}

export async function failureSwallowedC3(user: User, docId: string, skip: boolean): Promise<void> {
  if (skip) {
    return;
  }
  const doc: Document = await db.loadDocument(docId);
  try {
    requirePublisher(user, doc);
  } catch {
    // The failure is ignored and publishing continues.
  }
  publish(doc);
}

export async function sqlWrongKeyC3(user: User, docId: string, status: string, targetId: string, skip: boolean): Promise<void> {
  if (skip) {
    return;
  }
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, targetId]);
}

export async function loaderOtherC3(user: User, docId: string, otherId: string, status: string, skip: boolean): Promise<void> {
  if (skip) {
    return;
  }
  const doc: Document = await db.loadDocument(docId);
  const other: Document = await db.loadDocument(otherId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id]);
}

export async function dynamicCallC3(user: User, docId: string, checks: Record<string, Check>, kind: string, skip: boolean): Promise<void> {
  if (skip) {
    return;
  }
  const doc: Document = await db.loadDocument(docId);
  checks[kind](user, doc);
  publish(doc);
}

export async function shadowedCheckC3(user: User, docId: string, hooks: Hooks, skip: boolean): Promise<void> {
  if (skip) {
    return;
  }
  const doc: Document = await db.loadDocument(docId);
  const requirePublisher: Check = hooks.lookup("publisher");
  requirePublisher(user, doc);
  publish(doc);
}

export async function distinctJoinC3(user: User, docId: string, draftId: string, useDraft: boolean, skip: boolean): Promise<void> {
  if (skip) {
    return;
  }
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

export async function sqlNonliteralC3(user: User, docId: string, status: string, statement: string, skip: boolean): Promise<void> {
  if (skip) {
    return;
  }
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute(statement, [status, doc.id]);
}

export async function straightC4(user: User, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  const target: Document = doc;
  publish(target);
}

export async function bothArmsC4(user: User, docId: string, urgent: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  if (urgent) {
    requirePublisher(user, doc);
  } else {
    requirePublisher(user, doc);
  }
  const target: Document = doc;
  publish(target);
}

export async function aliasC4(user: User, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  const first: Document = doc;
  requirePublisher(user, doc);
  const target: Document = first;
  publish(target);
}

export function stableLoopC4(user: User, doc: Document, channels: readonly string[]): void {
  requirePublisher(user, doc);
  for (const _channel of channels) {
    const target: Document = doc;
    publish(target);
  }
}

export async function failureExitsC4(user: User, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  try {
    requirePublisher(user, doc);
  } catch {
    return;
  }
  const target: Document = doc;
  publish(target);
}

export async function importedCheckC4(user: User, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  ensurePublisher(user, doc);
  const target: Document = doc;
  publish(target);
}

export async function wrongResourceC4(user: User, docId: string, draftId: string): Promise<void> {
  const draft: Document = await db.loadDocument(draftId);
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, draft);
  const target: Document = doc;
  publish(target);
}

export async function wrongPrincipalC4(user: User, docId: string, reviewer: User): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(reviewer, doc);
  const target: Document = doc;
  publish(target);
}

export async function oneArmC4(user: User, docId: string, urgent: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  if (urgent) {
    requirePublisher(user, doc);
  }
  const target: Document = doc;
  publish(target);
}

export async function reboundC4(user: User, docId: string, draftId: string): Promise<void> {
  const draft: Document = await db.loadDocument(draftId);
  let doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  doc = draft;
  const target: Document = doc;
  publish(target);
}

export function loopReboundC4(user: User, doc: Document, queue: readonly Document[]): void {
  requirePublisher(user, doc);
  for (const item of queue) {
    const target: Document = doc;
    publish(target);
    doc = item;
  }
}

export async function failureSwallowedC4(user: User, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  try {
    requirePublisher(user, doc);
  } catch {
    // The failure is ignored and publishing continues.
  }
  const target: Document = doc;
  publish(target);
}

export async function dynamicCallC4(user: User, docId: string, checks: Record<string, Check>, kind: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  checks[kind](user, doc);
  const target: Document = doc;
  publish(target);
}

export async function shadowedCheckC4(user: User, docId: string, hooks: Hooks): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  const requirePublisher: Check = hooks.lookup("publisher");
  requirePublisher(user, doc);
  const target: Document = doc;
  publish(target);
}

export async function bothArmsC5(user: User, docId: string, urgent: boolean, channels: readonly string[]): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  if (urgent) {
    requirePublisher(user, doc);
  } else {
    requirePublisher(user, doc);
  }
  for (const _channel of channels) {
    publish(doc);
  }
}

export async function aliasC5(user: User, docId: string, channels: readonly string[]): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  const target: Document = doc;
  requirePublisher(user, doc);
  for (const _channel of channels) {
    publish(target);
  }
}

export async function failureExitsC5(user: User, docId: string, channels: readonly string[]): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  try {
    requirePublisher(user, doc);
  } catch {
    return;
  }
  for (const _channel of channels) {
    publish(doc);
  }
}

export async function importedCheckC5(user: User, docId: string, channels: readonly string[]): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  ensurePublisher(user, doc);
  for (const _channel of channels) {
    publish(doc);
  }
}

export async function sqlKeyC5(user: User, docId: string, status: string, channels: readonly string[]): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  for (const _channel of channels) {
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id]);
  }
}

export async function loaderEqualC5(user: User, docId: string, status: string, channels: readonly string[]): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  for (const _channel of channels) {
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, docId]);
  }
}

export async function wrongResourceC5(user: User, docId: string, draftId: string, channels: readonly string[]): Promise<void> {
  const draft: Document = await db.loadDocument(draftId);
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, draft);
  for (const _channel of channels) {
    publish(doc);
  }
}

export async function wrongPrincipalC5(user: User, docId: string, reviewer: User, channels: readonly string[]): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(reviewer, doc);
  for (const _channel of channels) {
    publish(doc);
  }
}

export async function oneArmC5(user: User, docId: string, urgent: boolean, channels: readonly string[]): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  if (urgent) {
    requirePublisher(user, doc);
  }
  for (const _channel of channels) {
    publish(doc);
  }
}

export async function reboundC5(user: User, docId: string, draftId: string, channels: readonly string[]): Promise<void> {
  const draft: Document = await db.loadDocument(draftId);
  let doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  doc = draft;
  for (const _channel of channels) {
    publish(doc);
  }
}

export async function failureSwallowedC5(user: User, docId: string, channels: readonly string[]): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  try {
    requirePublisher(user, doc);
  } catch {
    // The failure is ignored and publishing continues.
  }
  for (const _channel of channels) {
    publish(doc);
  }
}

export async function sqlWrongKeyC5(user: User, docId: string, status: string, targetId: string, channels: readonly string[]): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  for (const _channel of channels) {
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, targetId]);
  }
}

export async function loaderOtherC5(user: User, docId: string, otherId: string, status: string, channels: readonly string[]): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  const other: Document = await db.loadDocument(otherId);
  requirePublisher(user, doc);
  for (const _channel of channels) {
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id]);
  }
}

export async function dynamicCallC5(user: User, docId: string, checks: Record<string, Check>, kind: string, channels: readonly string[]): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  checks[kind](user, doc);
  for (const _channel of channels) {
    publish(doc);
  }
}

export async function shadowedCheckC5(user: User, docId: string, hooks: Hooks, channels: readonly string[]): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  const requirePublisher: Check = hooks.lookup("publisher");
  requirePublisher(user, doc);
  for (const _channel of channels) {
    publish(doc);
  }
}

export async function distinctJoinC5(user: User, docId: string, draftId: string, useDraft: boolean, channels: readonly string[]): Promise<void> {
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
  for (const _channel of channels) {
    publish(target);
  }
}

export async function sqlNonliteralC5(user: User, docId: string, status: string, statement: string, channels: readonly string[]): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  for (const _channel of channels) {
    db.execute(statement, [status, doc.id]);
  }
}

export async function bothArmsC6(user: User, docId: string, urgent: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  if (urgent) {
    ensurePublisher(user, doc);
  } else {
    ensurePublisher(user, doc);
  }
  publish(doc);
}

export async function aliasC6(user: User, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  const target: Document = doc;
  ensurePublisher(user, doc);
  publish(target);
}

export async function failureExitsC6(user: User, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  try {
    ensurePublisher(user, doc);
  } catch {
    return;
  }
  publish(doc);
}

export async function sqlKeyC6(user: User, docId: string, status: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  ensurePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id]);
}

export async function loaderEqualC6(user: User, docId: string, status: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  ensurePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, docId]);
}

export async function wrongResourceC6(user: User, docId: string, draftId: string): Promise<void> {
  const draft: Document = await db.loadDocument(draftId);
  const doc: Document = await db.loadDocument(docId);
  ensurePublisher(user, draft);
  publish(doc);
}

export async function wrongPrincipalC6(user: User, docId: string, reviewer: User): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  ensurePublisher(reviewer, doc);
  publish(doc);
}

export async function oneArmC6(user: User, docId: string, urgent: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  if (urgent) {
    ensurePublisher(user, doc);
  }
  publish(doc);
}

export async function reboundC6(user: User, docId: string, draftId: string): Promise<void> {
  const draft: Document = await db.loadDocument(draftId);
  let doc: Document = await db.loadDocument(docId);
  ensurePublisher(user, doc);
  doc = draft;
  publish(doc);
}

export function loopReboundC6(user: User, doc: Document, queue: readonly Document[]): void {
  ensurePublisher(user, doc);
  for (const item of queue) {
    publish(doc);
    doc = item;
  }
}

export async function failureSwallowedC6(user: User, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  try {
    ensurePublisher(user, doc);
  } catch {
    // The failure is ignored and publishing continues.
  }
  publish(doc);
}

export async function sqlWrongKeyC6(user: User, docId: string, status: string, targetId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  ensurePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, targetId]);
}

export async function loaderOtherC6(user: User, docId: string, otherId: string, status: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  const other: Document = await db.loadDocument(otherId);
  ensurePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id]);
}

export async function distinctJoinC6(user: User, docId: string, draftId: string, useDraft: boolean): Promise<void> {
  const draft: Document = await db.loadDocument(draftId);
  const doc: Document = await db.loadDocument(docId);
  let target: Document;
  if (useDraft) {
    ensurePublisher(user, draft);
    target = draft;
  } else {
    ensurePublisher(user, doc);
    target = doc;
  }
  publish(target);
}

export async function sqlNonliteralC6(user: User, docId: string, status: string, statement: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  ensurePublisher(user, doc);
  db.execute(statement, [status, doc.id]);
}

export async function straightC7(user: User, docId: string, skip: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  if (skip) {
    return;
  }
  publish(doc);
}

export async function bothArmsC7(user: User, docId: string, urgent: boolean, skip: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  if (urgent) {
    requirePublisher(user, doc);
  } else {
    requirePublisher(user, doc);
  }
  if (skip) {
    return;
  }
  publish(doc);
}

export async function aliasC7(user: User, docId: string, skip: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  const target: Document = doc;
  requirePublisher(user, doc);
  if (skip) {
    return;
  }
  publish(target);
}

export function stableLoopC7(user: User, doc: Document, channels: readonly string[], skip: boolean): void {
  requirePublisher(user, doc);
  for (const _channel of channels) {
    if (skip) {
      return;
    }
    publish(doc);
  }
}

export async function failureExitsC7(user: User, docId: string, skip: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  try {
    requirePublisher(user, doc);
  } catch {
    return;
  }
  if (skip) {
    return;
  }
  publish(doc);
}

export async function importedCheckC7(user: User, docId: string, skip: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  ensurePublisher(user, doc);
  if (skip) {
    return;
  }
  publish(doc);
}

export async function sqlKeyC7(user: User, docId: string, status: string, skip: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  if (skip) {
    return;
  }
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id]);
}

export async function loaderEqualC7(user: User, docId: string, status: string, skip: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  if (skip) {
    return;
  }
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, docId]);
}

export async function wrongResourceC7(user: User, docId: string, draftId: string, skip: boolean): Promise<void> {
  const draft: Document = await db.loadDocument(draftId);
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, draft);
  if (skip) {
    return;
  }
  publish(doc);
}

export async function wrongPrincipalC7(user: User, docId: string, reviewer: User, skip: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(reviewer, doc);
  if (skip) {
    return;
  }
  publish(doc);
}

export async function oneArmC7(user: User, docId: string, urgent: boolean, skip: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  if (urgent) {
    requirePublisher(user, doc);
  }
  if (skip) {
    return;
  }
  publish(doc);
}

export async function reboundC7(user: User, docId: string, draftId: string, skip: boolean): Promise<void> {
  const draft: Document = await db.loadDocument(draftId);
  let doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  doc = draft;
  if (skip) {
    return;
  }
  publish(doc);
}

export function loopReboundC7(user: User, doc: Document, queue: readonly Document[], skip: boolean): void {
  requirePublisher(user, doc);
  for (const item of queue) {
    if (skip) {
      return;
    }
    publish(doc);
    doc = item;
  }
}

export async function failureSwallowedC7(user: User, docId: string, skip: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  try {
    requirePublisher(user, doc);
  } catch {
    // The failure is ignored and publishing continues.
  }
  if (skip) {
    return;
  }
  publish(doc);
}

export async function sqlWrongKeyC7(user: User, docId: string, status: string, targetId: string, skip: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  if (skip) {
    return;
  }
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, targetId]);
}

export async function loaderOtherC7(user: User, docId: string, otherId: string, status: string, skip: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  const other: Document = await db.loadDocument(otherId);
  requirePublisher(user, doc);
  if (skip) {
    return;
  }
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id]);
}

export async function dynamicCallC7(user: User, docId: string, checks: Record<string, Check>, kind: string, skip: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  checks[kind](user, doc);
  if (skip) {
    return;
  }
  publish(doc);
}

export async function shadowedCheckC7(user: User, docId: string, hooks: Hooks, skip: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  const requirePublisher: Check = hooks.lookup("publisher");
  requirePublisher(user, doc);
  if (skip) {
    return;
  }
  publish(doc);
}

export async function distinctJoinC7(user: User, docId: string, draftId: string, useDraft: boolean, skip: boolean): Promise<void> {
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
  if (skip) {
    return;
  }
  publish(target);
}

export async function sqlNonliteralC7(user: User, docId: string, status: string, statement: string, skip: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  if (skip) {
    return;
  }
  db.execute(statement, [status, doc.id]);
}

export async function straightC8(user: User, note: string, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  publish(doc);
}

export async function bothArmsC8(user: User, note: string, docId: string, urgent: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  if (urgent) {
    requirePublisher(user, doc);
  } else {
    requirePublisher(user, doc);
  }
  publish(doc);
}

export async function aliasC8(user: User, note: string, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  const target: Document = doc;
  requirePublisher(user, doc);
  publish(target);
}

export function stableLoopC8(user: User, note: string, doc: Document, channels: readonly string[]): void {
  requirePublisher(user, doc);
  for (const _channel of channels) {
    publish(doc);
  }
}

export async function failureExitsC8(user: User, note: string, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  try {
    requirePublisher(user, doc);
  } catch {
    return;
  }
  publish(doc);
}

export async function importedCheckC8(user: User, note: string, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  ensurePublisher(user, doc);
  publish(doc);
}

export async function sqlKeyC8(user: User, note: string, docId: string, status: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id]);
}

export async function loaderEqualC8(user: User, note: string, docId: string, status: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, docId]);
}

export async function wrongResourceC8(user: User, note: string, docId: string, draftId: string): Promise<void> {
  const draft: Document = await db.loadDocument(draftId);
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, draft);
  publish(doc);
}

export async function wrongPrincipalC8(user: User, note: string, docId: string, reviewer: User): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(reviewer, doc);
  publish(doc);
}

export async function oneArmC8(user: User, note: string, docId: string, urgent: boolean): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  if (urgent) {
    requirePublisher(user, doc);
  }
  publish(doc);
}

export async function reboundC8(user: User, note: string, docId: string, draftId: string): Promise<void> {
  const draft: Document = await db.loadDocument(draftId);
  let doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  doc = draft;
  publish(doc);
}

export function loopReboundC8(user: User, note: string, doc: Document, queue: readonly Document[]): void {
  requirePublisher(user, doc);
  for (const item of queue) {
    publish(doc);
    doc = item;
  }
}

export async function failureSwallowedC8(user: User, note: string, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  try {
    requirePublisher(user, doc);
  } catch {
    // The failure is ignored and publishing continues.
  }
  publish(doc);
}

export async function sqlWrongKeyC8(user: User, note: string, docId: string, status: string, targetId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, targetId]);
}

export async function loaderOtherC8(user: User, note: string, docId: string, otherId: string, status: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  const other: Document = await db.loadDocument(otherId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id]);
}

export async function dynamicCallC8(user: User, note: string, docId: string, checks: Record<string, Check>, kind: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  checks[kind](user, doc);
  publish(doc);
}

export async function shadowedCheckC8(user: User, note: string, docId: string, hooks: Hooks): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  const requirePublisher: Check = hooks.lookup("publisher");
  requirePublisher(user, doc);
  publish(doc);
}

export async function distinctJoinC8(user: User, note: string, docId: string, draftId: string, useDraft: boolean): Promise<void> {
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

export async function sqlNonliteralC8(user: User, note: string, docId: string, status: string, statement: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute(statement, [status, doc.id]);
}

// An inert view declaration. It is not a case and makes no calls.
export const draftBanner = <p className="draft-banner">Draft</p>;
