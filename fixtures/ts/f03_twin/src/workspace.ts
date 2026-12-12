// src/workspace.ts
import { requireServiceWrite, requireWorkspaceAdmin, requireLogin } from "./auth";
import { db } from "./db";

export async function updateWorkspace(user, wsId, name, viaService) {
  const ws = await db.loadWorkspace(wsId);
  if (viaService) { await requireServiceWrite(user, ws); }
  else            { await requireLogin(user); }
  await db.query("UPDATE workspaces SET name = $1 WHERE id = $2", [name, ws.id]);
}
