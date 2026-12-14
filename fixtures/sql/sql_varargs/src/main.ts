import { admin } from "./auth";
import { query, queryArr } from "./db";
import { pick } from "./util";

export async function varargsOk(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("UPDATE workspaces SET name = $1 WHERE id = $2", name, ws.id);
}

export async function varargsWrong(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("UPDATE workspaces SET name = $1 WHERE id = $2", ws.id, otherId);
}

export async function varargsTooFew(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("UPDATE workspaces SET name = $1 WHERE id = $2", name);
}

export async function varargsTooMany(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("UPDATE workspaces SET name = $1 WHERE id = $2", name, ws.id, otherId);
}

export async function varargsSpread(u, ws, otherId, name) {
  admin(u, ws.id);
  await query("UPDATE workspaces SET name = $1 WHERE id = $2", ...[name, ws.id]);
}

export async function varargsCallKey(u, ws, otherId, name) {
  const k = pick()[0];
  admin(u, k);
  await query("UPDATE workspaces SET name = $1 WHERE id = $2", name, k);
}

export async function arrayCallKey(u, ws, otherId, name) {
  const k = pick()[0];
  admin(u, k);
  await queryArr("UPDATE workspaces SET name = $1 WHERE id = $2", [name, k]);
}
