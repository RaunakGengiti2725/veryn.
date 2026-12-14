import { admin } from "./auth";
import { query } from "./db";

export async function insertWrong(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("INSERT INTO projects (workspace_id, name) VALUES ($1, $2)", [otherId, ws.id]);
}

export async function insertWrongReordered(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("INSERT INTO projects (name, workspace_id) VALUES ($1, $2)", [ws.id, otherId]);
}
