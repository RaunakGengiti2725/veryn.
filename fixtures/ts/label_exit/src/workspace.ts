import { requireWorkspaceAdmin } from "./auth";
import { saveWorkspace } from "./db";

export async function updateWorkspace(user, ws, other, mode) {
  authorize: {
    if (mode) {
      await requireWorkspaceAdmin(user, ws);
      break authorize;
    }
    await requireWorkspaceAdmin(user, ws);
  }
  await saveWorkspace(ws, {});
}
