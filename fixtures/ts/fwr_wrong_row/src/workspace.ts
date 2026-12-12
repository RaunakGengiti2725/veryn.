import { requireWorkspaceAdmin } from "./auth";
import { db } from "./db";

export async function updateWorkspace(user, ws, name, body) {
  await requireWorkspaceAdmin(user, ws);
  await db.query("UPDATE workspaces SET name = $1 WHERE id = $2", [name, body.targetId]);
}
