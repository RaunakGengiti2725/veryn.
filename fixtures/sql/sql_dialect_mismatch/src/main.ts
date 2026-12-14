import { admin } from "./auth";
import { query, queryLite } from "./db";

export async function questionUnderPg(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("UPDATE workspaces SET name = ? WHERE id = ?", [name, ws.id]);
}

export async function dollarUnderLite(u, ws, otherId, name) {
  admin(u, ws.id);
  await queryLite("UPDATE workspaces SET name = $1 WHERE id = $2", [name, ws.id]);
}
