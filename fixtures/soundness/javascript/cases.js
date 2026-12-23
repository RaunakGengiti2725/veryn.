// Inert conformance input for static analysis only. Do not execute it.
import { requirePublisher } from "./auth.js";
import { requirePublisher as ensurePublisher } from "./auth.js";
import { db, publish } from "./store.js";

export async function straightC0(user, docId) {
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  publish(doc);
}

export async function bothArmsC0(user, docId, urgent) {
  const doc = await db.loadDocument(docId);
  if (urgent) {
    requirePublisher(user, doc);
  } else {
    requirePublisher(user, doc);
  }
  publish(doc);
}

export async function aliasC0(user, docId) {
  const doc = await db.loadDocument(docId);
  const target = doc;
  requirePublisher(user, doc);
  publish(target);
}

export function stableLoopC0(user, doc, channels) {
  requirePublisher(user, doc);
  for (const _channel of channels) {
    publish(doc);
  }
}

export async function failureExitsC0(user, docId) {
  const doc = await db.loadDocument(docId);
  try {
    requirePublisher(user, doc);
  } catch {
    return;
  }
  publish(doc);
}

export async function importedCheckC0(user, docId) {
  const doc = await db.loadDocument(docId);
  ensurePublisher(user, doc);
  publish(doc);
}

export async function sqlKeyC0(user, docId, status) {
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id]);
}

export async function loaderEqualC0(user, docId, status) {
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, docId]);
}

export async function wrongResourceC0(user, docId, draftId) {
  const draft = await db.loadDocument(draftId);
  const doc = await db.loadDocument(docId);
  requirePublisher(user, draft);
  publish(doc);
}

export async function wrongPrincipalC0(user, docId, reviewer) {
  const doc = await db.loadDocument(docId);
  requirePublisher(reviewer, doc);
  publish(doc);
}

export async function oneArmC0(user, docId, urgent) {
  const doc = await db.loadDocument(docId);
  if (urgent) {
    requirePublisher(user, doc);
  }
  publish(doc);
}

export async function reboundC0(user, docId, draftId) {
  const draft = await db.loadDocument(draftId);
  let doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  doc = draft;
  publish(doc);
}

export function loopReboundC0(user, doc, queue) {
  requirePublisher(user, doc);
  for (const item of queue) {
    publish(doc);
    doc = item;
  }
}

export async function failureSwallowedC0(user, docId) {
  const doc = await db.loadDocument(docId);
  try {
    requirePublisher(user, doc);
  } catch {
    // The failure is ignored and publishing continues.
  }
  publish(doc);
}

export async function sqlWrongKeyC0(user, docId, status, targetId) {
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, targetId]);
}

export async function loaderOtherC0(user, docId, otherId, status) {
  const doc = await db.loadDocument(docId);
  const other = await db.loadDocument(otherId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id]);
}

export async function dynamicCallC0(user, docId, checks, kind) {
  const doc = await db.loadDocument(docId);
  checks[kind](user, doc);
  publish(doc);
}

export async function shadowedCheckC0(user, docId, hooks) {
  const doc = await db.loadDocument(docId);
  const requirePublisher = hooks.lookup("publisher");
  requirePublisher(user, doc);
  publish(doc);
}

export async function distinctJoinC0(user, docId, draftId, useDraft) {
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

export async function sqlNonliteralC0(user, docId, status, statement) {
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute(statement, [status, doc.id]);
}

export async function straightC1(user, docId) {
  const doc = await db.loadDocument(docId);
  {
    requirePublisher(user, doc);
    publish(doc);
  }
}

export async function bothArmsC1(user, docId, urgent) {
  const doc = await db.loadDocument(docId);
  {
    if (urgent) {
      requirePublisher(user, doc);
    } else {
      requirePublisher(user, doc);
    }
    publish(doc);
  }
}

export async function aliasC1(user, docId) {
  const doc = await db.loadDocument(docId);
  {
    const target = doc;
    requirePublisher(user, doc);
    publish(target);
  }
}

export function stableLoopC1(user, doc, channels) {
  {
    requirePublisher(user, doc);
    for (const _channel of channels) {
      publish(doc);
    }
  }
}

export async function failureExitsC1(user, docId) {
  const doc = await db.loadDocument(docId);
  {
    try {
      requirePublisher(user, doc);
    } catch {
      return;
    }
    publish(doc);
  }
}

export async function importedCheckC1(user, docId) {
  const doc = await db.loadDocument(docId);
  {
    ensurePublisher(user, doc);
    publish(doc);
  }
}

export async function sqlKeyC1(user, docId, status) {
  const doc = await db.loadDocument(docId);
  {
    requirePublisher(user, doc);
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id]);
  }
}

export async function loaderEqualC1(user, docId, status) {
  const doc = await db.loadDocument(docId);
  {
    requirePublisher(user, doc);
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, docId]);
  }
}

export async function wrongResourceC1(user, docId, draftId) {
  const draft = await db.loadDocument(draftId);
  const doc = await db.loadDocument(docId);
  {
    requirePublisher(user, draft);
    publish(doc);
  }
}

export async function wrongPrincipalC1(user, docId, reviewer) {
  const doc = await db.loadDocument(docId);
  {
    requirePublisher(reviewer, doc);
    publish(doc);
  }
}

export async function oneArmC1(user, docId, urgent) {
  const doc = await db.loadDocument(docId);
  {
    if (urgent) {
      requirePublisher(user, doc);
    }
    publish(doc);
  }
}

export async function reboundC1(user, docId, draftId) {
  const draft = await db.loadDocument(draftId);
  let doc = await db.loadDocument(docId);
  {
    requirePublisher(user, doc);
    doc = draft;
    publish(doc);
  }
}

export function loopReboundC1(user, doc, queue) {
  {
    requirePublisher(user, doc);
    for (const item of queue) {
      publish(doc);
      doc = item;
    }
  }
}

export async function failureSwallowedC1(user, docId) {
  const doc = await db.loadDocument(docId);
  {
    try {
      requirePublisher(user, doc);
    } catch {
      // The failure is ignored and publishing continues.
    }
    publish(doc);
  }
}

export async function sqlWrongKeyC1(user, docId, status, targetId) {
  const doc = await db.loadDocument(docId);
  {
    requirePublisher(user, doc);
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, targetId]);
  }
}

export async function loaderOtherC1(user, docId, otherId, status) {
  const doc = await db.loadDocument(docId);
  const other = await db.loadDocument(otherId);
  {
    requirePublisher(user, doc);
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id]);
  }
}

export async function dynamicCallC1(user, docId, checks, kind) {
  const doc = await db.loadDocument(docId);
  {
    checks[kind](user, doc);
    publish(doc);
  }
}

export async function shadowedCheckC1(user, docId, hooks) {
  const doc = await db.loadDocument(docId);
  {
    const requirePublisher = hooks.lookup("publisher");
    requirePublisher(user, doc);
    publish(doc);
  }
}

export async function distinctJoinC1(user, docId, draftId, useDraft) {
  const draft = await db.loadDocument(draftId);
  const doc = await db.loadDocument(docId);
  {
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
}

export async function sqlNonliteralC1(user, docId, status, statement) {
  const doc = await db.loadDocument(docId);
  {
    requirePublisher(user, doc);
    db.execute(statement, [status, doc.id]);
  }
}

export async function straightC2(user, docId, flag) {
  const doc = await db.loadDocument(docId);
  if (flag) {
    requirePublisher(user, doc);
    publish(doc);
  }
}

export async function bothArmsC2(user, docId, urgent, flag) {
  const doc = await db.loadDocument(docId);
  if (flag) {
    if (urgent) {
      requirePublisher(user, doc);
    } else {
      requirePublisher(user, doc);
    }
    publish(doc);
  }
}

export async function aliasC2(user, docId, flag) {
  const doc = await db.loadDocument(docId);
  if (flag) {
    const target = doc;
    requirePublisher(user, doc);
    publish(target);
  }
}

export function stableLoopC2(user, doc, channels, flag) {
  if (flag) {
    requirePublisher(user, doc);
    for (const _channel of channels) {
      publish(doc);
    }
  }
}

export async function failureExitsC2(user, docId, flag) {
  const doc = await db.loadDocument(docId);
  if (flag) {
    try {
      requirePublisher(user, doc);
    } catch {
      return;
    }
    publish(doc);
  }
}

export async function importedCheckC2(user, docId, flag) {
  const doc = await db.loadDocument(docId);
  if (flag) {
    ensurePublisher(user, doc);
    publish(doc);
  }
}

export async function sqlKeyC2(user, docId, status, flag) {
  const doc = await db.loadDocument(docId);
  if (flag) {
    requirePublisher(user, doc);
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id]);
  }
}

export async function loaderEqualC2(user, docId, status, flag) {
  const doc = await db.loadDocument(docId);
  if (flag) {
    requirePublisher(user, doc);
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, docId]);
  }
}

export async function wrongResourceC2(user, docId, draftId, flag) {
  const draft = await db.loadDocument(draftId);
  const doc = await db.loadDocument(docId);
  if (flag) {
    requirePublisher(user, draft);
    publish(doc);
  }
}

export async function wrongPrincipalC2(user, docId, reviewer, flag) {
  const doc = await db.loadDocument(docId);
  if (flag) {
    requirePublisher(reviewer, doc);
    publish(doc);
  }
}

export async function oneArmC2(user, docId, urgent, flag) {
  const doc = await db.loadDocument(docId);
  if (flag) {
    if (urgent) {
      requirePublisher(user, doc);
    }
    publish(doc);
  }
}

export async function reboundC2(user, docId, draftId, flag) {
  const draft = await db.loadDocument(draftId);
  let doc = await db.loadDocument(docId);
  if (flag) {
    requirePublisher(user, doc);
    doc = draft;
    publish(doc);
  }
}

export function loopReboundC2(user, doc, queue, flag) {
  if (flag) {
    requirePublisher(user, doc);
    for (const item of queue) {
      publish(doc);
      doc = item;
    }
  }
}

export async function failureSwallowedC2(user, docId, flag) {
  const doc = await db.loadDocument(docId);
  if (flag) {
    try {
      requirePublisher(user, doc);
    } catch {
      // The failure is ignored and publishing continues.
    }
    publish(doc);
  }
}

export async function sqlWrongKeyC2(user, docId, status, targetId, flag) {
  const doc = await db.loadDocument(docId);
  if (flag) {
    requirePublisher(user, doc);
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, targetId]);
  }
}

export async function loaderOtherC2(user, docId, otherId, status, flag) {
  const doc = await db.loadDocument(docId);
  const other = await db.loadDocument(otherId);
  if (flag) {
    requirePublisher(user, doc);
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id]);
  }
}

export async function dynamicCallC2(user, docId, checks, kind, flag) {
  const doc = await db.loadDocument(docId);
  if (flag) {
    checks[kind](user, doc);
    publish(doc);
  }
}

export async function shadowedCheckC2(user, docId, hooks, flag) {
  const doc = await db.loadDocument(docId);
  if (flag) {
    const requirePublisher = hooks.lookup("publisher");
    requirePublisher(user, doc);
    publish(doc);
  }
}

export async function distinctJoinC2(user, docId, draftId, useDraft, flag) {
  const draft = await db.loadDocument(draftId);
  const doc = await db.loadDocument(docId);
  if (flag) {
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
}

export async function sqlNonliteralC2(user, docId, status, statement, flag) {
  const doc = await db.loadDocument(docId);
  if (flag) {
    requirePublisher(user, doc);
    db.execute(statement, [status, doc.id]);
  }
}

export async function straightC3(user, docId, skip) {
  if (skip) {
    return;
  }
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  publish(doc);
}

export async function bothArmsC3(user, docId, urgent, skip) {
  if (skip) {
    return;
  }
  const doc = await db.loadDocument(docId);
  if (urgent) {
    requirePublisher(user, doc);
  } else {
    requirePublisher(user, doc);
  }
  publish(doc);
}

export async function aliasC3(user, docId, skip) {
  if (skip) {
    return;
  }
  const doc = await db.loadDocument(docId);
  const target = doc;
  requirePublisher(user, doc);
  publish(target);
}

export function stableLoopC3(user, doc, channels, skip) {
  if (skip) {
    return;
  }
  requirePublisher(user, doc);
  for (const _channel of channels) {
    publish(doc);
  }
}

export async function failureExitsC3(user, docId, skip) {
  if (skip) {
    return;
  }
  const doc = await db.loadDocument(docId);
  try {
    requirePublisher(user, doc);
  } catch {
    return;
  }
  publish(doc);
}

export async function importedCheckC3(user, docId, skip) {
  if (skip) {
    return;
  }
  const doc = await db.loadDocument(docId);
  ensurePublisher(user, doc);
  publish(doc);
}

export async function sqlKeyC3(user, docId, status, skip) {
  if (skip) {
    return;
  }
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id]);
}

export async function loaderEqualC3(user, docId, status, skip) {
  if (skip) {
    return;
  }
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, docId]);
}

export async function wrongResourceC3(user, docId, draftId, skip) {
  if (skip) {
    return;
  }
  const draft = await db.loadDocument(draftId);
  const doc = await db.loadDocument(docId);
  requirePublisher(user, draft);
  publish(doc);
}

export async function wrongPrincipalC3(user, docId, reviewer, skip) {
  if (skip) {
    return;
  }
  const doc = await db.loadDocument(docId);
  requirePublisher(reviewer, doc);
  publish(doc);
}

export async function oneArmC3(user, docId, urgent, skip) {
  if (skip) {
    return;
  }
  const doc = await db.loadDocument(docId);
  if (urgent) {
    requirePublisher(user, doc);
  }
  publish(doc);
}

export async function reboundC3(user, docId, draftId, skip) {
  if (skip) {
    return;
  }
  const draft = await db.loadDocument(draftId);
  let doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  doc = draft;
  publish(doc);
}

export function loopReboundC3(user, doc, queue, skip) {
  if (skip) {
    return;
  }
  requirePublisher(user, doc);
  for (const item of queue) {
    publish(doc);
    doc = item;
  }
}

export async function failureSwallowedC3(user, docId, skip) {
  if (skip) {
    return;
  }
  const doc = await db.loadDocument(docId);
  try {
    requirePublisher(user, doc);
  } catch {
    // The failure is ignored and publishing continues.
  }
  publish(doc);
}

export async function sqlWrongKeyC3(user, docId, status, targetId, skip) {
  if (skip) {
    return;
  }
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, targetId]);
}

export async function loaderOtherC3(user, docId, otherId, status, skip) {
  if (skip) {
    return;
  }
  const doc = await db.loadDocument(docId);
  const other = await db.loadDocument(otherId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id]);
}

export async function dynamicCallC3(user, docId, checks, kind, skip) {
  if (skip) {
    return;
  }
  const doc = await db.loadDocument(docId);
  checks[kind](user, doc);
  publish(doc);
}

export async function shadowedCheckC3(user, docId, hooks, skip) {
  if (skip) {
    return;
  }
  const doc = await db.loadDocument(docId);
  const requirePublisher = hooks.lookup("publisher");
  requirePublisher(user, doc);
  publish(doc);
}

export async function distinctJoinC3(user, docId, draftId, useDraft, skip) {
  if (skip) {
    return;
  }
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

export async function sqlNonliteralC3(user, docId, status, statement, skip) {
  if (skip) {
    return;
  }
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute(statement, [status, doc.id]);
}

export async function straightC4(user, docId) {
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  const target = doc;
  publish(target);
}

export async function bothArmsC4(user, docId, urgent) {
  const doc = await db.loadDocument(docId);
  if (urgent) {
    requirePublisher(user, doc);
  } else {
    requirePublisher(user, doc);
  }
  const target = doc;
  publish(target);
}

export async function aliasC4(user, docId) {
  const doc = await db.loadDocument(docId);
  const first = doc;
  requirePublisher(user, doc);
  const target = first;
  publish(target);
}

export function stableLoopC4(user, doc, channels) {
  requirePublisher(user, doc);
  for (const _channel of channels) {
    const target = doc;
    publish(target);
  }
}

export async function failureExitsC4(user, docId) {
  const doc = await db.loadDocument(docId);
  try {
    requirePublisher(user, doc);
  } catch {
    return;
  }
  const target = doc;
  publish(target);
}

export async function importedCheckC4(user, docId) {
  const doc = await db.loadDocument(docId);
  ensurePublisher(user, doc);
  const target = doc;
  publish(target);
}

export async function wrongResourceC4(user, docId, draftId) {
  const draft = await db.loadDocument(draftId);
  const doc = await db.loadDocument(docId);
  requirePublisher(user, draft);
  const target = doc;
  publish(target);
}

export async function wrongPrincipalC4(user, docId, reviewer) {
  const doc = await db.loadDocument(docId);
  requirePublisher(reviewer, doc);
  const target = doc;
  publish(target);
}

export async function oneArmC4(user, docId, urgent) {
  const doc = await db.loadDocument(docId);
  if (urgent) {
    requirePublisher(user, doc);
  }
  const target = doc;
  publish(target);
}

export async function reboundC4(user, docId, draftId) {
  const draft = await db.loadDocument(draftId);
  let doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  doc = draft;
  const target = doc;
  publish(target);
}

export function loopReboundC4(user, doc, queue) {
  requirePublisher(user, doc);
  for (const item of queue) {
    const target = doc;
    publish(target);
    doc = item;
  }
}

export async function failureSwallowedC4(user, docId) {
  const doc = await db.loadDocument(docId);
  try {
    requirePublisher(user, doc);
  } catch {
    // The failure is ignored and publishing continues.
  }
  const target = doc;
  publish(target);
}

export async function dynamicCallC4(user, docId, checks, kind) {
  const doc = await db.loadDocument(docId);
  checks[kind](user, doc);
  const target = doc;
  publish(target);
}

export async function shadowedCheckC4(user, docId, hooks) {
  const doc = await db.loadDocument(docId);
  const requirePublisher = hooks.lookup("publisher");
  requirePublisher(user, doc);
  const target = doc;
  publish(target);
}

export async function bothArmsC5(user, docId, urgent, channels) {
  const doc = await db.loadDocument(docId);
  if (urgent) {
    requirePublisher(user, doc);
  } else {
    requirePublisher(user, doc);
  }
  for (const _channel of channels) {
    publish(doc);
  }
}

export async function aliasC5(user, docId, channels) {
  const doc = await db.loadDocument(docId);
  const target = doc;
  requirePublisher(user, doc);
  for (const _channel of channels) {
    publish(target);
  }
}

export async function failureExitsC5(user, docId, channels) {
  const doc = await db.loadDocument(docId);
  try {
    requirePublisher(user, doc);
  } catch {
    return;
  }
  for (const _channel of channels) {
    publish(doc);
  }
}

export async function importedCheckC5(user, docId, channels) {
  const doc = await db.loadDocument(docId);
  ensurePublisher(user, doc);
  for (const _channel of channels) {
    publish(doc);
  }
}

export async function sqlKeyC5(user, docId, status, channels) {
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  for (const _channel of channels) {
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id]);
  }
}

export async function loaderEqualC5(user, docId, status, channels) {
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  for (const _channel of channels) {
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, docId]);
  }
}

export async function wrongResourceC5(user, docId, draftId, channels) {
  const draft = await db.loadDocument(draftId);
  const doc = await db.loadDocument(docId);
  requirePublisher(user, draft);
  for (const _channel of channels) {
    publish(doc);
  }
}

export async function wrongPrincipalC5(user, docId, reviewer, channels) {
  const doc = await db.loadDocument(docId);
  requirePublisher(reviewer, doc);
  for (const _channel of channels) {
    publish(doc);
  }
}

export async function oneArmC5(user, docId, urgent, channels) {
  const doc = await db.loadDocument(docId);
  if (urgent) {
    requirePublisher(user, doc);
  }
  for (const _channel of channels) {
    publish(doc);
  }
}

export async function reboundC5(user, docId, draftId, channels) {
  const draft = await db.loadDocument(draftId);
  let doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  doc = draft;
  for (const _channel of channels) {
    publish(doc);
  }
}

export async function failureSwallowedC5(user, docId, channels) {
  const doc = await db.loadDocument(docId);
  try {
    requirePublisher(user, doc);
  } catch {
    // The failure is ignored and publishing continues.
  }
  for (const _channel of channels) {
    publish(doc);
  }
}

export async function sqlWrongKeyC5(user, docId, status, targetId, channels) {
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  for (const _channel of channels) {
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, targetId]);
  }
}

export async function loaderOtherC5(user, docId, otherId, status, channels) {
  const doc = await db.loadDocument(docId);
  const other = await db.loadDocument(otherId);
  requirePublisher(user, doc);
  for (const _channel of channels) {
    db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id]);
  }
}

export async function dynamicCallC5(user, docId, checks, kind, channels) {
  const doc = await db.loadDocument(docId);
  checks[kind](user, doc);
  for (const _channel of channels) {
    publish(doc);
  }
}

export async function shadowedCheckC5(user, docId, hooks, channels) {
  const doc = await db.loadDocument(docId);
  const requirePublisher = hooks.lookup("publisher");
  requirePublisher(user, doc);
  for (const _channel of channels) {
    publish(doc);
  }
}

export async function distinctJoinC5(user, docId, draftId, useDraft, channels) {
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
  for (const _channel of channels) {
    publish(target);
  }
}

export async function sqlNonliteralC5(user, docId, status, statement, channels) {
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  for (const _channel of channels) {
    db.execute(statement, [status, doc.id]);
  }
}

export async function bothArmsC6(user, docId, urgent) {
  const doc = await db.loadDocument(docId);
  if (urgent) {
    ensurePublisher(user, doc);
  } else {
    ensurePublisher(user, doc);
  }
  publish(doc);
}

export async function aliasC6(user, docId) {
  const doc = await db.loadDocument(docId);
  const target = doc;
  ensurePublisher(user, doc);
  publish(target);
}

export async function failureExitsC6(user, docId) {
  const doc = await db.loadDocument(docId);
  try {
    ensurePublisher(user, doc);
  } catch {
    return;
  }
  publish(doc);
}

export async function sqlKeyC6(user, docId, status) {
  const doc = await db.loadDocument(docId);
  ensurePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id]);
}

export async function loaderEqualC6(user, docId, status) {
  const doc = await db.loadDocument(docId);
  ensurePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, docId]);
}

export async function wrongResourceC6(user, docId, draftId) {
  const draft = await db.loadDocument(draftId);
  const doc = await db.loadDocument(docId);
  ensurePublisher(user, draft);
  publish(doc);
}

export async function wrongPrincipalC6(user, docId, reviewer) {
  const doc = await db.loadDocument(docId);
  ensurePublisher(reviewer, doc);
  publish(doc);
}

export async function oneArmC6(user, docId, urgent) {
  const doc = await db.loadDocument(docId);
  if (urgent) {
    ensurePublisher(user, doc);
  }
  publish(doc);
}

export async function reboundC6(user, docId, draftId) {
  const draft = await db.loadDocument(draftId);
  let doc = await db.loadDocument(docId);
  ensurePublisher(user, doc);
  doc = draft;
  publish(doc);
}

export function loopReboundC6(user, doc, queue) {
  ensurePublisher(user, doc);
  for (const item of queue) {
    publish(doc);
    doc = item;
  }
}

export async function failureSwallowedC6(user, docId) {
  const doc = await db.loadDocument(docId);
  try {
    ensurePublisher(user, doc);
  } catch {
    // The failure is ignored and publishing continues.
  }
  publish(doc);
}

export async function sqlWrongKeyC6(user, docId, status, targetId) {
  const doc = await db.loadDocument(docId);
  ensurePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, targetId]);
}

export async function loaderOtherC6(user, docId, otherId, status) {
  const doc = await db.loadDocument(docId);
  const other = await db.loadDocument(otherId);
  ensurePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id]);
}

export async function distinctJoinC6(user, docId, draftId, useDraft) {
  const draft = await db.loadDocument(draftId);
  const doc = await db.loadDocument(docId);
  let target;
  if (useDraft) {
    ensurePublisher(user, draft);
    target = draft;
  } else {
    ensurePublisher(user, doc);
    target = doc;
  }
  publish(target);
}

export async function sqlNonliteralC6(user, docId, status, statement) {
  const doc = await db.loadDocument(docId);
  ensurePublisher(user, doc);
  db.execute(statement, [status, doc.id]);
}

export async function straightC7(user, docId, skip) {
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  if (skip) {
    return;
  }
  publish(doc);
}

export async function bothArmsC7(user, docId, urgent, skip) {
  const doc = await db.loadDocument(docId);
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

export async function aliasC7(user, docId, skip) {
  const doc = await db.loadDocument(docId);
  const target = doc;
  requirePublisher(user, doc);
  if (skip) {
    return;
  }
  publish(target);
}

export function stableLoopC7(user, doc, channels, skip) {
  requirePublisher(user, doc);
  for (const _channel of channels) {
    if (skip) {
      return;
    }
    publish(doc);
  }
}

export async function failureExitsC7(user, docId, skip) {
  const doc = await db.loadDocument(docId);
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

export async function importedCheckC7(user, docId, skip) {
  const doc = await db.loadDocument(docId);
  ensurePublisher(user, doc);
  if (skip) {
    return;
  }
  publish(doc);
}

export async function sqlKeyC7(user, docId, status, skip) {
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  if (skip) {
    return;
  }
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id]);
}

export async function loaderEqualC7(user, docId, status, skip) {
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  if (skip) {
    return;
  }
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, docId]);
}

export async function wrongResourceC7(user, docId, draftId, skip) {
  const draft = await db.loadDocument(draftId);
  const doc = await db.loadDocument(docId);
  requirePublisher(user, draft);
  if (skip) {
    return;
  }
  publish(doc);
}

export async function wrongPrincipalC7(user, docId, reviewer, skip) {
  const doc = await db.loadDocument(docId);
  requirePublisher(reviewer, doc);
  if (skip) {
    return;
  }
  publish(doc);
}

export async function oneArmC7(user, docId, urgent, skip) {
  const doc = await db.loadDocument(docId);
  if (urgent) {
    requirePublisher(user, doc);
  }
  if (skip) {
    return;
  }
  publish(doc);
}

export async function reboundC7(user, docId, draftId, skip) {
  const draft = await db.loadDocument(draftId);
  let doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  doc = draft;
  if (skip) {
    return;
  }
  publish(doc);
}

export function loopReboundC7(user, doc, queue, skip) {
  requirePublisher(user, doc);
  for (const item of queue) {
    if (skip) {
      return;
    }
    publish(doc);
    doc = item;
  }
}

export async function failureSwallowedC7(user, docId, skip) {
  const doc = await db.loadDocument(docId);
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

export async function sqlWrongKeyC7(user, docId, status, targetId, skip) {
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  if (skip) {
    return;
  }
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, targetId]);
}

export async function loaderOtherC7(user, docId, otherId, status, skip) {
  const doc = await db.loadDocument(docId);
  const other = await db.loadDocument(otherId);
  requirePublisher(user, doc);
  if (skip) {
    return;
  }
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id]);
}

export async function dynamicCallC7(user, docId, checks, kind, skip) {
  const doc = await db.loadDocument(docId);
  checks[kind](user, doc);
  if (skip) {
    return;
  }
  publish(doc);
}

export async function shadowedCheckC7(user, docId, hooks, skip) {
  const doc = await db.loadDocument(docId);
  const requirePublisher = hooks.lookup("publisher");
  requirePublisher(user, doc);
  if (skip) {
    return;
  }
  publish(doc);
}

export async function distinctJoinC7(user, docId, draftId, useDraft, skip) {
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
  if (skip) {
    return;
  }
  publish(target);
}

export async function sqlNonliteralC7(user, docId, status, statement, skip) {
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  if (skip) {
    return;
  }
  db.execute(statement, [status, doc.id]);
}

export async function straightC8(user, note, docId) {
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  publish(doc);
}

export async function bothArmsC8(user, note, docId, urgent) {
  const doc = await db.loadDocument(docId);
  if (urgent) {
    requirePublisher(user, doc);
  } else {
    requirePublisher(user, doc);
  }
  publish(doc);
}

export async function aliasC8(user, note, docId) {
  const doc = await db.loadDocument(docId);
  const target = doc;
  requirePublisher(user, doc);
  publish(target);
}

export function stableLoopC8(user, note, doc, channels) {
  requirePublisher(user, doc);
  for (const _channel of channels) {
    publish(doc);
  }
}

export async function failureExitsC8(user, note, docId) {
  const doc = await db.loadDocument(docId);
  try {
    requirePublisher(user, doc);
  } catch {
    return;
  }
  publish(doc);
}

export async function importedCheckC8(user, note, docId) {
  const doc = await db.loadDocument(docId);
  ensurePublisher(user, doc);
  publish(doc);
}

export async function sqlKeyC8(user, note, docId, status) {
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc.id]);
}

export async function loaderEqualC8(user, note, docId, status) {
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, docId]);
}

export async function wrongResourceC8(user, note, docId, draftId) {
  const draft = await db.loadDocument(draftId);
  const doc = await db.loadDocument(docId);
  requirePublisher(user, draft);
  publish(doc);
}

export async function wrongPrincipalC8(user, note, docId, reviewer) {
  const doc = await db.loadDocument(docId);
  requirePublisher(reviewer, doc);
  publish(doc);
}

export async function oneArmC8(user, note, docId, urgent) {
  const doc = await db.loadDocument(docId);
  if (urgent) {
    requirePublisher(user, doc);
  }
  publish(doc);
}

export async function reboundC8(user, note, docId, draftId) {
  const draft = await db.loadDocument(draftId);
  let doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  doc = draft;
  publish(doc);
}

export function loopReboundC8(user, note, doc, queue) {
  requirePublisher(user, doc);
  for (const item of queue) {
    publish(doc);
    doc = item;
  }
}

export async function failureSwallowedC8(user, note, docId) {
  const doc = await db.loadDocument(docId);
  try {
    requirePublisher(user, doc);
  } catch {
    // The failure is ignored and publishing continues.
  }
  publish(doc);
}

export async function sqlWrongKeyC8(user, note, docId, status, targetId) {
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, targetId]);
}

export async function loaderOtherC8(user, note, docId, otherId, status) {
  const doc = await db.loadDocument(docId);
  const other = await db.loadDocument(otherId);
  requirePublisher(user, doc);
  db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id]);
}

export async function dynamicCallC8(user, note, docId, checks, kind) {
  const doc = await db.loadDocument(docId);
  checks[kind](user, doc);
  publish(doc);
}

export async function shadowedCheckC8(user, note, docId, hooks) {
  const doc = await db.loadDocument(docId);
  const requirePublisher = hooks.lookup("publisher");
  requirePublisher(user, doc);
  publish(doc);
}

export async function distinctJoinC8(user, note, docId, draftId, useDraft) {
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

export async function sqlNonliteralC8(user, note, docId, status, statement) {
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  db.execute(statement, [status, doc.id]);
}
