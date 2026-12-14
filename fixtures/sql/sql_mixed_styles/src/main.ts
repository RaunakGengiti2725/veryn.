import { admin } from "./auth";
import { query, queryLite } from "./db";

export async function mixedPg(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("UPDATE workspaces SET name = $1 WHERE id = ?", [name, ws.id]);
}

export async function mixedLite(u, ws, otherId, name) {
  admin(u, ws.id);
  await queryLite("UPDATE workspaces SET name = $1 WHERE id = ?", [name, ws.id]);
}

export async function bareAndNumbered(u, ws, otherId, name) {
  admin(u, ws.id);
  await queryLite("UPDATE workspaces SET name = ? WHERE id = ?1", [name, ws.id]);
}

export async function bareAndNamed(u, ws, otherId, name) {
  admin(u, ws.id);
  await queryLite("UPDATE workspaces SET name = ? WHERE id = :id", [name, ws.id]);
}
