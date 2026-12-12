import { check } from "./login";
import { db } from "./db";
export async function updateWorkspace(user, ws, name) {
  await check(user, ws);
  await db.query("UPDATE workspaces SET name = $1 WHERE id = $2", [name, ws.id]);
}
