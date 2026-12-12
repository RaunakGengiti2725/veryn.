// src/workspace.ts
import { requireServiceWrite, requireWorkspaceAdmin } from "./auth";
import { db } from "./db";

export async function updateWorkspace(user, wsId, name, viaService) {
  const ws = await db.loadWorkspace(wsId);
  const unrelated = 1;
  if (viaService) { await requireServiceWrite(user, ws); }
  else            { await requireWorkspaceAdmin(user, ws); }
  await db.query("UPDATE workspaces SET name = $1 WHERE id = $2", [name, ws.id]);
}
