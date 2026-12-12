import { requireWorkspaceAdmin } from "./auth";
import { db } from "./db";

export async function updateWorkspace(user, first, second, name) {
  let ws = await db.loadWorkspace(first);
  await requireWorkspaceAdmin(user, ws);
  ws = await db.loadWorkspace(second);
  await db.query("UPDATE workspaces SET name = $1 WHERE id = $2", [name, ws.id]);
}
