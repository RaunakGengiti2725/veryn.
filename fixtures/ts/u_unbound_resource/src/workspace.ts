import { db } from "./db";

export async function updateWorkspace(user, ids, i, name) {
  await db.query("UPDATE workspaces SET name = $1 WHERE id = $2", [name, ids[i]]);
}
