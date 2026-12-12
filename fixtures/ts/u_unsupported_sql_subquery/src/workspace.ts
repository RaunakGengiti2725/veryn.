import { db } from "./db";

export async function updateWorkspace(user, ws, name) {
  await db.query("UPDATE workspaces SET name = $1 WHERE id = (SELECT id FROM workspaces WHERE id = $2)", [name, ws.id]);
}
