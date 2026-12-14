import { admin } from "./auth";
import { query } from "./db";

export async function forUpdateOk(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("SELECT name FROM workspaces WHERE id = $1 FOR UPDATE", [ws.id]);
}

export async function forUpdateWrong(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("SELECT name FROM workspaces WHERE id = $1 FOR UPDATE", [otherId]);
}

export async function selectOk(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("SELECT name FROM workspaces WHERE id = $1", [ws.id]);
}

export async function forShare(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("SELECT name FROM workspaces WHERE id = $1 FOR SHARE", [ws.id]);
}

export async function forUpdateNowait(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("SELECT name FROM workspaces WHERE id = $1 FOR UPDATE NOWAIT", [ws.id]);
}
