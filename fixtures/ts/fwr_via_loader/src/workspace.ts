import { requireWorkspaceAdmin } from "./auth";
import { db } from "./db";

export async function updateWorkspace(user, first, second, name) {
  const ws = await db.loadWorkspace(first);
  const other = await db.loadWorkspace(second);
  await requireWorkspaceAdmin(user, ws);
  await db.query("UPDATE workspaces SET name = $1 WHERE id = $2", [name, other.id]);
}
