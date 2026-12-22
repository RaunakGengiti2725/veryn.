import { requireWorkspaceAdmin } from "./auth";
import { loadWorkspace, saveWorkspace } from "./db";

export async function updateWorkspace(user, wsId, other, mode) {
  const ws = await loadWorkspace(wsId);
  authorize: {
    if (mode) {
      await requireWorkspaceAdmin(user, ws);
      break authorize;
    }
    await requireWorkspaceAdmin(user, ws);
  }
  await saveWorkspace(ws, {});
}
