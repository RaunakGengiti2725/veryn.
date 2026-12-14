import { admin } from "./auth";
import { query } from "./db";

export async function deleteWrong(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("DELETE FROM workspaces WHERE id = $1", [otherId]);
}
