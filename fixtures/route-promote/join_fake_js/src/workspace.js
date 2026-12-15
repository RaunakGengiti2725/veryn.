import { requireServiceWrite, requireWorkspaceAdmin } from "fakelib";
import { db } from "dblib";

export async function updateWorkspace(user, ws, name, viaService) {
  if (viaService) { await requireServiceWrite(user, ws); }
  else            { await requireWorkspaceAdmin(user, ws); }
  await db.query("UPDATE workspaces SET name = $1 WHERE id = $2", [name, ws.id]);
}
