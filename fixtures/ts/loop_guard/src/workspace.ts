import { requireWorkspaceAdmin } from "./auth";
import { saveWorkspace } from "./db";

export async function updateWorkspace(user, ws, other, mode) {
  await requireWorkspaceAdmin(user, other);
  while (mode) {
    ws = other;
    await saveWorkspace(ws, {});
  }
}
