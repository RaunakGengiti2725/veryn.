import { admin } from "./auth";
import { query } from "./db";

export async function noParentColumn(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("INSERT INTO projects (name) VALUES ($1)", [name]);
}

export async function literalParent(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("INSERT INTO projects (workspace_id, name) VALUES (7, $1)", [name]);
}

export async function upsert(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("INSERT INTO projects (workspace_id, name) VALUES ($1, $2) ON CONFLICT (id) DO UPDATE SET name = $2", [ws.id, name]);
}

export async function multiRow(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("INSERT INTO projects (workspace_id, name) VALUES ($1, $2), ($3, $4)", [ws.id, name, otherId, name]);
}

export async function insertSelect(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("INSERT INTO projects (workspace_id, name) SELECT $1, name FROM projects", [ws.id]);
}
