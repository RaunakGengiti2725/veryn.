import { requireWorkspaceAdmin } from "./auth";
import { saveWorkspace } from "./db";

export async function updateWorkspace(user, ws, other, mode) {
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
