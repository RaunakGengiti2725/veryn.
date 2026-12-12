import { db } from "./db";

export async function updateWorkspace(user, ws, name) {
  await db.query("UPDATE workspaces SET name = $1 FROM teams JOIN members ON teams.id = members.team WHERE workspaces.id = $2", [name, ws.id]);
}
