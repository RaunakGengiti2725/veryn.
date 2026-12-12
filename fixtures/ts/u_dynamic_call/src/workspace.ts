import { db } from "./db";

export async function updateWorkspace(user, ws, name, checks, kind) {
  await checks[kind](user, ws);
  await db.query("UPDATE workspaces SET name = $1 WHERE id = $2", [name, ws.id]);
}
