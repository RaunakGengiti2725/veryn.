import { requireWorkspaceAdmin } from "./auth";
import { loadWorkspace, saveWorkspace } from "./db";

export async function updateWorkspace(user, wsId, otherId, mode) {
  let ws = await loadWorkspace(wsId);
  const other = await loadWorkspace(otherId);
  await requireWorkspaceAdmin(user, other);
  while (mode) {
    ws = other;
    await saveWorkspace(ws, {});
  }
}
