import { db } from "./db";

export async function updateWorkspace(user, ws, name) {
  await db.query("UPDATE projects SET name = $1 WHERE id = $2", [name, ws.id]);
}
