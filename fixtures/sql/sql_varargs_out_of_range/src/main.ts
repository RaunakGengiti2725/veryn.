import { admin } from "./auth";
import { query } from "./db";

export async function outOfRange(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("UPDATE workspaces SET name = $1 WHERE id = $2", name, ws.id);
}
