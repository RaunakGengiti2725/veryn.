import { requireWorkspaceAdmin } from "./auth";
import { loadWorkspace, saveWorkspace } from "./db";

export async function updateWorkspace(user, wsId, other, mode) {
  const ws = await loadWorkspace(wsId);
  switch (mode) {
    case 1:
      await requireWorkspaceAdmin(user, ws);
      // Fall through without evaluating the next case expression.
    case await requireWorkspaceAdmin(user, ws):
      await saveWorkspace(ws, {});
      break;
    default:
      return;
  }
}
