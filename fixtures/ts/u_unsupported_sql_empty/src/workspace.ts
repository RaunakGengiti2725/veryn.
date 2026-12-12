import { db } from "./db";

export async function updateWorkspace(user, ws, name) {
  await db.query("", [name, ws.id]);
}
