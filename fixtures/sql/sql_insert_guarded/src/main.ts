import { admin } from "./auth";
import { query } from "./db";

export async function insertOk(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("INSERT INTO projects (workspace_id, name) VALUES ($1, $2)", [ws.id, name]);
}

export async function insertOkReordered(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("INSERT INTO projects (name, workspace_id) VALUES ($1, $2)", [name, ws.id]);
}
