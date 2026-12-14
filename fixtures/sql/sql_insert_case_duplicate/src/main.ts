import { admin } from "./auth";
import { query } from "./db";

export async function insertCaseDupWrongFirst(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("INSERT INTO projects (WORKSPACE_ID, workspace_id, name) VALUES (?, ?, ?)", [otherId, ws.id, name]);
}

export async function insertCaseDupGuardedFirst(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("INSERT INTO projects (workspace_id, Workspace_Id, name) VALUES (?, ?, ?)", [ws.id, otherId, name]);
}
