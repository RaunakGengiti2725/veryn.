import { admin } from "./auth";
import { query } from "./db";

export async function updateFrom(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("UPDATE workspaces SET name = t.n FROM t WHERE workspaces.id = $1", [ws.id]);
}

export async function cte(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("WITH t AS (SELECT 1) UPDATE workspaces SET name = $1 WHERE id = $2", [name, ws.id]);
}
