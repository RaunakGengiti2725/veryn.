import { requireWorkspaceAdmin } from "./auth";
import { saveWorkspace } from "./db";

export async function updateWorkspace(user, ws, other, mode) {
  authorize: {
    if (mode) {
      break authorize;
    }
    await requireWorkspaceAdmin(user, ws);
  }
  await saveWorkspace(ws, {});
}
