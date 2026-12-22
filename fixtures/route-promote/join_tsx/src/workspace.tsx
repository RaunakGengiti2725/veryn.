import { requireServiceWrite, requireWorkspaceAdmin } from "authlib";
import { db } from "dblib";

export async function updateWorkspace(user, id, name, viaService) {
  if (viaService) { await requireServiceWrite(user, id); }
  else            { await requireWorkspaceAdmin(user, id); }
  await db.query("UPDATE workspaces SET name = $1 WHERE id = $2", [name, id]);
}
