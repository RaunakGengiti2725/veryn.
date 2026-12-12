import { db } from "./db";

export async function updateWorkspace(user, ws, name) {
  const statement = "UPDATE workspaces SET name = $1 WHERE id = $2";
  await db.query(statement, [name, ws.id]);
}
