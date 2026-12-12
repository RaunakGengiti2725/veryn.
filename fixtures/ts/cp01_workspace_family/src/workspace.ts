import { requireServiceWrite, requireWorkspaceAdmin } from "./auth";
import { loadWorkspace, saveWorkspace } from "./db";

// Valid alternate-branch join. Expected: EstablishedUnderModel.
export async function renameJoin(user, wsId, name, viaService) {
  const ws = await loadWorkspace(wsId);
  if (viaService) {
    await requireServiceWrite(user, ws);
  } else {
    await requireWorkspaceAdmin(user, ws);
  }
  await saveWorkspace(ws, { name });
}

// Wrong resource: the guard covers ws, the sink writes other. Expected: StaticCandidate.
export async function renameWrongResource(user, wsId, otherId, name) {
  const ws = await loadWorkspace(wsId);
  const other = await loadWorkspace(otherId);
  await requireWorkspaceAdmin(user, ws);
  await saveWorkspace(other, { name });
}

// Unsupported: the guard is picked by a computed key. Expected: Unknown(DynamicCall).
export async function renameDynamic(user, wsId, name, checks, kind) {
  const ws = await loadWorkspace(wsId);
  await checks[kind](user, ws);
  await saveWorkspace(ws, { name });
}
