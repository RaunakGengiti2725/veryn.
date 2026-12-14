// Inert conformance input for static analysis only. Do not execute it.
import { requirePublisher } from "./auth";
import { requirePublisher as ensurePublisher } from "./auth";
import type { Document, Hooks, User } from "./model";
import { db, publish } from "./store";

type Check = (user: User, doc: Document) => void;

export function straightC0(user: User, doc: Document): void {
  requirePublisher(user, doc);
  publish(doc);
}

export function bothArmsC0(user: User, doc: Document, urgent: boolean): void {
  if (urgent) {
    requirePublisher(user, doc);
  } else {
    requirePublisher(user, doc);
  }
  publish(doc);
}

export function aliasC0(user: User, doc: Document): void {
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

export function failureExitsC0(user: User, doc: Document): void {
  try {
    requirePublisher(user, doc);
  } catch {
    return;
  }
  publish(doc);
}

export function importedCheckC0(user: User, doc: Document): void {
  ensurePublisher(user, doc);
  publish(doc);
}

export function sqlKeyC0(user: User, doc: Document, status: string): void {
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id]);
}

export async function loaderEqualC0(user: User, docId: string, status: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, docId]);
}

export function wrongResourceC0(user: User, doc: Document, draft: Document): void {
  requirePublisher(user, draft);
  publish(doc);
}

export function wrongPrincipalC0(user: User, doc: Document, reviewer: User): void {
  requirePublisher(reviewer, doc);
  publish(doc);
}

export function oneArmC0(user: User, doc: Document, urgent: boolean): void {
  if (urgent) {
    requirePublisher(user, doc);
  }
  publish(doc);
}

export function reboundC0(user: User, doc: Document, draft: Document): void {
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

export function failureSwallowedC0(user: User, doc: Document): void {
  try {
    requirePublisher(user, doc);
  } catch {
    // The failure is ignored and publishing continues.
  }
  publish(doc);
}

export function sqlWrongKeyC0(user: User, doc: Document, status: string, targetId: string): void {
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, targetId]);
}

export async function loaderOtherC0(user: User, docId: string, otherId: string, status: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  const other: Document = await db.loadDocument(otherId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id]);
}

export function dynamicCallC0(user: User, doc: Document, checks: Record<string, Check>, kind: string): void {
  checks[kind](user, doc);
  publish(doc);
}

export function shadowedCheckC0(user: User, doc: Document, hooks: Hooks): void {
  const requirePublisher: Check = hooks.lookup("publisher");
  requirePublisher(user, doc);
  publish(doc);
}

export function distinctJoinC0(user: User, doc: Document, draft: Document, useDraft: boolean): void {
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

export function sqlNonliteralC0(user: User, doc: Document, status: string, statement: string): void {
  requirePublisher(user, doc);
  db.execute(statement, [status, doc.id]);
}

export function straightC1(user: User, doc: Document): void {
  {
    requirePublisher(user, doc);
    publish(doc);
  }
}

export function bothArmsC1(user: User, doc: Document, urgent: boolean): void {
  {
    if (urgent) {
      requirePublisher(user, doc);
    } else {
      requirePublisher(user, doc);
    }
    publish(doc);
  }
}

export function aliasC1(user: User, doc: Document): void {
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

export function failureExitsC1(user: User, doc: Document): void {
  {
    try {
      requirePublisher(user, doc);
    } catch {
      return;
    }
    publish(doc);
  }
}

export function importedCheckC1(user: User, doc: Document): void {
  {
    ensurePublisher(user, doc);
    publish(doc);
  }
}

export function sqlKeyC1(user: User, doc: Document, status: string): void {
  {
    requirePublisher(user, doc);
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id]);
  }
}

export async function loaderEqualC1(user: User, docId: string, status: string): Promise<void> {
  {
    const doc: Document = await db.loadDocument(docId);
    requirePublisher(user, doc);
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, docId]);
  }
}

export function wrongResourceC1(user: User, doc: Document, draft: Document): void {
  {
    requirePublisher(user, draft);
    publish(doc);
  }
}

export function wrongPrincipalC1(user: User, doc: Document, reviewer: User): void {
  {
    requirePublisher(reviewer, doc);
    publish(doc);
  }
}

export function oneArmC1(user: User, doc: Document, urgent: boolean): void {
  {
    if (urgent) {
      requirePublisher(user, doc);
    }
    publish(doc);
  }
}

export function reboundC1(user: User, doc: Document, draft: Document): void {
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

export function failureSwallowedC1(user: User, doc: Document): void {
  {
    try {
      requirePublisher(user, doc);
    } catch {
      // The failure is ignored and publishing continues.
    }
    publish(doc);
  }
}

export function sqlWrongKeyC1(user: User, doc: Document, status: string, targetId: string): void {
  {
    requirePublisher(user, doc);
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, targetId]);
  }
}

export async function loaderOtherC1(user: User, docId: string, otherId: string, status: string): Promise<void> {
  {
    const doc: Document = await db.loadDocument(docId);
    const other: Document = await db.loadDocument(otherId);
    requirePublisher(user, doc);
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id]);
  }
}

export function dynamicCallC1(user: User, doc: Document, checks: Record<string, Check>, kind: string): void {
  {
    checks[kind](user, doc);
    publish(doc);
  }
}

export function shadowedCheckC1(user: User, doc: Document, hooks: Hooks): void {
  {
    const requirePublisher: Check = hooks.lookup("publisher");
    requirePublisher(user, doc);
    publish(doc);
  }
}

export function distinctJoinC1(user: User, doc: Document, draft: Document, useDraft: boolean): void {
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

export function sqlNonliteralC1(user: User, doc: Document, status: string, statement: string): void {
  {
    requirePublisher(user, doc);
    db.execute(statement, [status, doc.id]);
  }
}

export function straightC2(user: User, doc: Document, flag: boolean): void {
  if (flag) {
    requirePublisher(user, doc);
    publish(doc);
  }
}

export function bothArmsC2(user: User, doc: Document, urgent: boolean, flag: boolean): void {
  if (flag) {
    if (urgent) {
      requirePublisher(user, doc);
    } else {
      requirePublisher(user, doc);
    }
    publish(doc);
  }
}

export function aliasC2(user: User, doc: Document, flag: boolean): void {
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

export function failureExitsC2(user: User, doc: Document, flag: boolean): void {
  if (flag) {
    try {
      requirePublisher(user, doc);
    } catch {
      return;
    }
    publish(doc);
  }
}

export function importedCheckC2(user: User, doc: Document, flag: boolean): void {
  if (flag) {
    ensurePublisher(user, doc);
    publish(doc);
  }
}

export function sqlKeyC2(user: User, doc: Document, status: string, flag: boolean): void {
  if (flag) {
    requirePublisher(user, doc);
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id]);
  }
}

export async function loaderEqualC2(user: User, docId: string, status: string, flag: boolean): Promise<void> {
  if (flag) {
    const doc: Document = await db.loadDocument(docId);
    requirePublisher(user, doc);
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, docId]);
  }
}

export function wrongResourceC2(user: User, doc: Document, draft: Document, flag: boolean): void {
  if (flag) {
    requirePublisher(user, draft);
    publish(doc);
  }
}

export function wrongPrincipalC2(user: User, doc: Document, reviewer: User, flag: boolean): void {
  if (flag) {
    requirePublisher(reviewer, doc);
    publish(doc);
  }
}

export function oneArmC2(user: User, doc: Document, urgent: boolean, flag: boolean): void {
  if (flag) {
    if (urgent) {
      requirePublisher(user, doc);
    }
    publish(doc);
  }
}

export function reboundC2(user: User, doc: Document, draft: Document, flag: boolean): void {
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

export function failureSwallowedC2(user: User, doc: Document, flag: boolean): void {
  if (flag) {
    try {
      requirePublisher(user, doc);
    } catch {
      // The failure is ignored and publishing continues.
    }
    publish(doc);
  }
}

export function sqlWrongKeyC2(user: User, doc: Document, status: string, targetId: string, flag: boolean): void {
  if (flag) {
    requirePublisher(user, doc);
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, targetId]);
  }
}

export async function loaderOtherC2(user: User, docId: string, otherId: string, status: string, flag: boolean): Promise<void> {
  if (flag) {
    const doc: Document = await db.loadDocument(docId);
    const other: Document = await db.loadDocument(otherId);
    requirePublisher(user, doc);
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id]);
  }
}

export function dynamicCallC2(user: User, doc: Document, checks: Record<string, Check>, kind: string, flag: boolean): void {
  if (flag) {
    checks[kind](user, doc);
    publish(doc);
  }
}

export function shadowedCheckC2(user: User, doc: Document, hooks: Hooks, flag: boolean): void {
  if (flag) {
    const requirePublisher: Check = hooks.lookup("publisher");
    requirePublisher(user, doc);
    publish(doc);
  }
}

export function distinctJoinC2(user: User, doc: Document, draft: Document, useDraft: boolean, flag: boolean): void {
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

export function sqlNonliteralC2(user: User, doc: Document, status: string, statement: string, flag: boolean): void {
  if (flag) {
    requirePublisher(user, doc);
    db.execute(statement, [status, doc.id]);
  }
}

export function straightC3(user: User, doc: Document, skip: boolean): void {
  if (skip) {
    return;
  }
  requirePublisher(user, doc);
  publish(doc);
}

export function bothArmsC3(user: User, doc: Document, urgent: boolean, skip: boolean): void {
  if (skip) {
    return;
  }
  if (urgent) {
    requirePublisher(user, doc);
  } else {
    requirePublisher(user, doc);
  }
  publish(doc);
}

export function aliasC3(user: User, doc: Document, skip: boolean): void {
  if (skip) {
    return;
  }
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

export function failureExitsC3(user: User, doc: Document, skip: boolean): void {
  if (skip) {
    return;
  }
  try {
    requirePublisher(user, doc);
  } catch {
    return;
  }
  publish(doc);
}

export function importedCheckC3(user: User, doc: Document, skip: boolean): void {
  if (skip) {
    return;
  }
  ensurePublisher(user, doc);
  publish(doc);
}

export function sqlKeyC3(user: User, doc: Document, status: string, skip: boolean): void {
  if (skip) {
    return;
  }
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

export function wrongResourceC3(user: User, doc: Document, draft: Document, skip: boolean): void {
  if (skip) {
    return;
  }
  requirePublisher(user, draft);
  publish(doc);
}

export function wrongPrincipalC3(user: User, doc: Document, reviewer: User, skip: boolean): void {
  if (skip) {
    return;
  }
  requirePublisher(reviewer, doc);
  publish(doc);
}

export function oneArmC3(user: User, doc: Document, urgent: boolean, skip: boolean): void {
  if (skip) {
    return;
  }
  if (urgent) {
    requirePublisher(user, doc);
  }
  publish(doc);
}

export function reboundC3(user: User, doc: Document, draft: Document, skip: boolean): void {
  if (skip) {
    return;
  }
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

export function failureSwallowedC3(user: User, doc: Document, skip: boolean): void {
  if (skip) {
    return;
  }
  try {
    requirePublisher(user, doc);
  } catch {
    // The failure is ignored and publishing continues.
  }
  publish(doc);
}

export function sqlWrongKeyC3(user: User, doc: Document, status: string, targetId: string, skip: boolean): void {
  if (skip) {
    return;
  }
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

export function dynamicCallC3(user: User, doc: Document, checks: Record<string, Check>, kind: string, skip: boolean): void {
  if (skip) {
    return;
  }
  checks[kind](user, doc);
  publish(doc);
}

export function shadowedCheckC3(user: User, doc: Document, hooks: Hooks, skip: boolean): void {
  if (skip) {
    return;
  }
  const requirePublisher: Check = hooks.lookup("publisher");
  requirePublisher(user, doc);
  publish(doc);
}

export function distinctJoinC3(user: User, doc: Document, draft: Document, useDraft: boolean, skip: boolean): void {
  if (skip) {
    return;
  }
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

export function sqlNonliteralC3(user: User, doc: Document, status: string, statement: string, skip: boolean): void {
  if (skip) {
    return;
  }
  requirePublisher(user, doc);
  db.execute(statement, [status, doc.id]);
}

export function straightC4(user: User, doc: Document): void {
  requirePublisher(user, doc);
  const target: Document = doc;
  publish(target);
}

export function bothArmsC4(user: User, doc: Document, urgent: boolean): void {
  if (urgent) {
    requirePublisher(user, doc);
  } else {
    requirePublisher(user, doc);
  }
  const target: Document = doc;
  publish(target);
}

export function aliasC4(user: User, doc: Document): void {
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

export function failureExitsC4(user: User, doc: Document): void {
  try {
    requirePublisher(user, doc);
  } catch {
    return;
  }
  const target: Document = doc;
  publish(target);
}

export function importedCheckC4(user: User, doc: Document): void {
  ensurePublisher(user, doc);
  const target: Document = doc;
  publish(target);
}

export function wrongResourceC4(user: User, doc: Document, draft: Document): void {
  requirePublisher(user, draft);
  const target: Document = doc;
  publish(target);
}

export function wrongPrincipalC4(user: User, doc: Document, reviewer: User): void {
  requirePublisher(reviewer, doc);
  const target: Document = doc;
  publish(target);
}

export function oneArmC4(user: User, doc: Document, urgent: boolean): void {
  if (urgent) {
    requirePublisher(user, doc);
  }
  const target: Document = doc;
  publish(target);
}

export function reboundC4(user: User, doc: Document, draft: Document): void {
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

export function failureSwallowedC4(user: User, doc: Document): void {
  try {
    requirePublisher(user, doc);
  } catch {
    // The failure is ignored and publishing continues.
  }
  const target: Document = doc;
  publish(target);
}

export function dynamicCallC4(user: User, doc: Document, checks: Record<string, Check>, kind: string): void {
  checks[kind](user, doc);
  const target: Document = doc;
  publish(target);
}

export function shadowedCheckC4(user: User, doc: Document, hooks: Hooks): void {
  const requirePublisher: Check = hooks.lookup("publisher");
  requirePublisher(user, doc);
  const target: Document = doc;
  publish(target);
}

export function bothArmsC5(user: User, doc: Document, urgent: boolean, channels: readonly string[]): void {
  if (urgent) {
    requirePublisher(user, doc);
  } else {
    requirePublisher(user, doc);
  }
  for (const _channel of channels) {
    publish(doc);
  }
}

export function aliasC5(user: User, doc: Document, channels: readonly string[]): void {
  const target: Document = doc;
  requirePublisher(user, doc);
  for (const _channel of channels) {
    publish(target);
  }
}

export function failureExitsC5(user: User, doc: Document, channels: readonly string[]): void {
  try {
    requirePublisher(user, doc);
  } catch {
    return;
  }
  for (const _channel of channels) {
    publish(doc);
  }
}

export function importedCheckC5(user: User, doc: Document, channels: readonly string[]): void {
  ensurePublisher(user, doc);
  for (const _channel of channels) {
    publish(doc);
  }
}

export function sqlKeyC5(user: User, doc: Document, status: string, channels: readonly string[]): void {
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

export function wrongResourceC5(user: User, doc: Document, draft: Document, channels: readonly string[]): void {
  requirePublisher(user, draft);
  for (const _channel of channels) {
    publish(doc);
  }
}

export function wrongPrincipalC5(user: User, doc: Document, reviewer: User, channels: readonly string[]): void {
  requirePublisher(reviewer, doc);
  for (const _channel of channels) {
    publish(doc);
  }
}

export function oneArmC5(user: User, doc: Document, urgent: boolean, channels: readonly string[]): void {
  if (urgent) {
    requirePublisher(user, doc);
  }
  for (const _channel of channels) {
    publish(doc);
  }
}

export function reboundC5(user: User, doc: Document, draft: Document, channels: readonly string[]): void {
  requirePublisher(user, doc);
  doc = draft;
  for (const _channel of channels) {
    publish(doc);
  }
}

export function failureSwallowedC5(user: User, doc: Document, channels: readonly string[]): void {
  try {
    requirePublisher(user, doc);
  } catch {
    // The failure is ignored and publishing continues.
  }
  for (const _channel of channels) {
    publish(doc);
  }
}

export function sqlWrongKeyC5(user: User, doc: Document, status: string, targetId: string, channels: readonly string[]): void {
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

export function dynamicCallC5(user: User, doc: Document, checks: Record<string, Check>, kind: string, channels: readonly string[]): void {
  checks[kind](user, doc);
  for (const _channel of channels) {
    publish(doc);
  }
}

export function shadowedCheckC5(user: User, doc: Document, hooks: Hooks, channels: readonly string[]): void {
  const requirePublisher: Check = hooks.lookup("publisher");
  requirePublisher(user, doc);
  for (const _channel of channels) {
    publish(doc);
  }
}

export function distinctJoinC5(user: User, doc: Document, draft: Document, useDraft: boolean, channels: readonly string[]): void {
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

export function sqlNonliteralC5(user: User, doc: Document, status: string, statement: string, channels: readonly string[]): void {
  requirePublisher(user, doc);
  for (const _channel of channels) {
    db.execute(statement, [status, doc.id]);
  }
}

export function bothArmsC6(user: User, doc: Document, urgent: boolean): void {
  if (urgent) {
    ensurePublisher(user, doc);
  } else {
    ensurePublisher(user, doc);
  }
  publish(doc);
}

export function aliasC6(user: User, doc: Document): void {
  const target: Document = doc;
  ensurePublisher(user, doc);
  publish(target);
}

export function failureExitsC6(user: User, doc: Document): void {
  try {
    ensurePublisher(user, doc);
  } catch {
    return;
  }
  publish(doc);
}

export function sqlKeyC6(user: User, doc: Document, status: string): void {
  ensurePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id]);
}

export async function loaderEqualC6(user: User, docId: string, status: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  ensurePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, docId]);
}

export function wrongResourceC6(user: User, doc: Document, draft: Document): void {
  ensurePublisher(user, draft);
  publish(doc);
}

export function wrongPrincipalC6(user: User, doc: Document, reviewer: User): void {
  ensurePublisher(reviewer, doc);
  publish(doc);
}

export function oneArmC6(user: User, doc: Document, urgent: boolean): void {
  if (urgent) {
    ensurePublisher(user, doc);
  }
  publish(doc);
}

export function reboundC6(user: User, doc: Document, draft: Document): void {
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

export function failureSwallowedC6(user: User, doc: Document): void {
  try {
    ensurePublisher(user, doc);
  } catch {
    // The failure is ignored and publishing continues.
  }
  publish(doc);
}

export function sqlWrongKeyC6(user: User, doc: Document, status: string, targetId: string): void {
  ensurePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, targetId]);
}

export async function loaderOtherC6(user: User, docId: string, otherId: string, status: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  const other: Document = await db.loadDocument(otherId);
  ensurePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id]);
}

export function distinctJoinC6(user: User, doc: Document, draft: Document, useDraft: boolean): void {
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

export function sqlNonliteralC6(user: User, doc: Document, status: string, statement: string): void {
  ensurePublisher(user, doc);
  db.execute(statement, [status, doc.id]);
}

export function straightC7(user: User, doc: Document, skip: boolean): void {
  requirePublisher(user, doc);
  if (skip) {
    return;
  }
  publish(doc);
}

export function bothArmsC7(user: User, doc: Document, urgent: boolean, skip: boolean): void {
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

export function aliasC7(user: User, doc: Document, skip: boolean): void {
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

export function failureExitsC7(user: User, doc: Document, skip: boolean): void {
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

export function importedCheckC7(user: User, doc: Document, skip: boolean): void {
  ensurePublisher(user, doc);
  if (skip) {
    return;
  }
  publish(doc);
}

export function sqlKeyC7(user: User, doc: Document, status: string, skip: boolean): void {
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

export function wrongResourceC7(user: User, doc: Document, draft: Document, skip: boolean): void {
  requirePublisher(user, draft);
  if (skip) {
    return;
  }
  publish(doc);
}

export function wrongPrincipalC7(user: User, doc: Document, reviewer: User, skip: boolean): void {
  requirePublisher(reviewer, doc);
  if (skip) {
    return;
  }
  publish(doc);
}

export function oneArmC7(user: User, doc: Document, urgent: boolean, skip: boolean): void {
  if (urgent) {
    requirePublisher(user, doc);
  }
  if (skip) {
    return;
  }
  publish(doc);
}

export function reboundC7(user: User, doc: Document, draft: Document, skip: boolean): void {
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

export function failureSwallowedC7(user: User, doc: Document, skip: boolean): void {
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

export function sqlWrongKeyC7(user: User, doc: Document, status: string, targetId: string, skip: boolean): void {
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

export function dynamicCallC7(user: User, doc: Document, checks: Record<string, Check>, kind: string, skip: boolean): void {
  checks[kind](user, doc);
  if (skip) {
    return;
  }
  publish(doc);
}

export function shadowedCheckC7(user: User, doc: Document, hooks: Hooks, skip: boolean): void {
  const requirePublisher: Check = hooks.lookup("publisher");
  requirePublisher(user, doc);
  if (skip) {
    return;
  }
  publish(doc);
}

export function distinctJoinC7(user: User, doc: Document, draft: Document, useDraft: boolean, skip: boolean): void {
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

export function sqlNonliteralC7(user: User, doc: Document, status: string, statement: string, skip: boolean): void {
  requirePublisher(user, doc);
  if (skip) {
    return;
  }
  db.execute(statement, [status, doc.id]);
}

export function straightC8(user: User, note: string, doc: Document): void {
  requirePublisher(user, doc);
  publish(doc);
}

export function bothArmsC8(user: User, note: string, doc: Document, urgent: boolean): void {
  if (urgent) {
    requirePublisher(user, doc);
  } else {
    requirePublisher(user, doc);
  }
  publish(doc);
}

export function aliasC8(user: User, note: string, doc: Document): void {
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

export function failureExitsC8(user: User, note: string, doc: Document): void {
  try {
    requirePublisher(user, doc);
  } catch {
    return;
  }
  publish(doc);
}

export function importedCheckC8(user: User, note: string, doc: Document): void {
  ensurePublisher(user, doc);
  publish(doc);
}

export function sqlKeyC8(user: User, note: string, doc: Document, status: string): void {
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id]);
}

export async function loaderEqualC8(user: User, note: string, docId: string, status: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, docId]);
}

export function wrongResourceC8(user: User, note: string, doc: Document, draft: Document): void {
  requirePublisher(user, draft);
  publish(doc);
}

export function wrongPrincipalC8(user: User, note: string, doc: Document, reviewer: User): void {
  requirePublisher(reviewer, doc);
  publish(doc);
}

export function oneArmC8(user: User, note: string, doc: Document, urgent: boolean): void {
  if (urgent) {
    requirePublisher(user, doc);
  }
  publish(doc);
}

export function reboundC8(user: User, note: string, doc: Document, draft: Document): void {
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

export function failureSwallowedC8(user: User, note: string, doc: Document): void {
  try {
    requirePublisher(user, doc);
  } catch {
    // The failure is ignored and publishing continues.
  }
  publish(doc);
}

export function sqlWrongKeyC8(user: User, note: string, doc: Document, status: string, targetId: string): void {
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, targetId]);
}

export async function loaderOtherC8(user: User, note: string, docId: string, otherId: string, status: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  const other: Document = await db.loadDocument(otherId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id]);
}

export function dynamicCallC8(user: User, note: string, doc: Document, checks: Record<string, Check>, kind: string): void {
  checks[kind](user, doc);
  publish(doc);
}

export function shadowedCheckC8(user: User, note: string, doc: Document, hooks: Hooks): void {
  const requirePublisher: Check = hooks.lookup("publisher");
  requirePublisher(user, doc);
  publish(doc);
}

export function distinctJoinC8(user: User, note: string, doc: Document, draft: Document, useDraft: boolean): void {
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

export function sqlNonliteralC8(user: User, note: string, doc: Document, status: string, statement: string): void {
  requirePublisher(user, doc);
  db.execute(statement, [status, doc.id]);
}

// An inert view declaration. It is not a case and makes no calls.
export const draftBanner = <p className="draft-banner">Draft</p>;
