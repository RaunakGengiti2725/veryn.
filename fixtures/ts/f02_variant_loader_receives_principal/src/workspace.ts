import { db } from "./db";

export async function updateWorkspace(user, id, name) {
  const ws = await db.getWorkspaceForUser(user, id);
  await db.query("UPDATE workspaces SET name = $1 WHERE id = $2", [name, ws.id]);
}
