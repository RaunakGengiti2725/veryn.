import { db } from "./db";
export function updateWorkspace(user, ws, name) {}
db.query("UPDATE workspaces SET name = $1 WHERE id = $2", ["sample", 1]);
