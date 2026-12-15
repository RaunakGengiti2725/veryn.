import { requireWorkspaceAdmin } from "authlib";
import { db } from "dblib";

export async function updateWorkspace(user, ws, name, body) {
  await requireWorkspaceAdmin(user, ws);
  await db.query("UPDATE workspaces SET name = $1 WHERE id = $2", [name, body.targetId]);
}
