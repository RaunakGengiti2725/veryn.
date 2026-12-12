import { db } from "./db";
export function updateWorkspace(user, ws, name) {}
async function helper(user, ws, name) {
  await db.query("UPDATE workspaces SET name = $1 WHERE id = $2", [name, ws.id]);
}
