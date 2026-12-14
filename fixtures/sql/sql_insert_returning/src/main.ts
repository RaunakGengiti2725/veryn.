import { admin } from "./auth";
import { query } from "./db";

export async function returningOk(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("INSERT INTO projects (workspace_id, name) VALUES ($1, $2) RETURNING id", [ws.id, name]);
}

export async function returningWrong(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("INSERT INTO projects (workspace_id, name) VALUES ($1, $2) RETURNING id, workspace_id", [otherId, name]);
}
