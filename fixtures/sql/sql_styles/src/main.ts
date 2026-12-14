import { admin } from "./auth";
import { query, queryLite } from "./db";

export async function dollarOk(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("UPDATE workspaces SET name = $1 WHERE id = $2", [name, ws.id]);
}

export async function dollarWrong(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("UPDATE workspaces SET name = $1 WHERE id = $2", [ws.id, otherId]);
}

export async function questionOk(u, ws, otherId, name) {
  admin(u, ws.id);
  await queryLite("UPDATE workspaces SET name = ? WHERE id = ?", [name, ws.id]);
}

export async function questionWrong(u, ws, otherId, name) {
  admin(u, ws.id);
  await queryLite("UPDATE workspaces SET name = ? WHERE id = ?", [ws.id, otherId]);
}

export async function colonName(u, ws, otherId, name) {
  admin(u, ws.id);
  await queryLite("UPDATE workspaces SET name = :name WHERE id = :id", { name: name, id: ws.id });
}

export async function percentS(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("UPDATE workspaces SET name = %s WHERE id = %s", [name, ws.id]);
}

export async function percentNamed(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("UPDATE workspaces SET name = %(name)s WHERE id = %(id)s", { name: name, id: ws.id });
}

export async function moduloOk(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("UPDATE workspaces SET n = n % 7, name = $1 WHERE id = $2", [name, ws.id]);
}

export async function moduloWrong(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("UPDATE workspaces SET n = n % 7, name = $1 WHERE id = $2", [ws.id, otherId]);
}

export async function moduloKey(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("UPDATE workspaces SET name = $1 WHERE id % 1000 = $2", [name, ws.id]);
}
