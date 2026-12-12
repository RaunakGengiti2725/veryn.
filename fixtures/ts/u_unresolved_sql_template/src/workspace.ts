import { db } from "./db";

export async function updateWorkspace(user, ws, name, id) {
  await db.query(`UPDATE workspaces SET name = $1 WHERE id = ${id}`, [name, ws.id]);
}
