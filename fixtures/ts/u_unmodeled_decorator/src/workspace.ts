import { db } from "./db";
class Workspace {
  @route
  async updateWorkspace(user, ws, name) {
    await db.query("UPDATE workspaces SET name = $1 WHERE id = $2", [name, ws.id]);
  }
}
