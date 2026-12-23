import { check } from "./admin";
import { db } from "./db";
export async function updateWorkspace(user, wsId, name) {
  const ws = await db.loadWorkspace(wsId);
  await check(user, ws);
  await db.query("UPDATE workspaces SET name = $1 WHERE id = $2", [name, ws.id]);
}
