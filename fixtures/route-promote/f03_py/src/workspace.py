from docflow.auth import require_service_write, require_workspace_admin
from docflow.db import db


async def update_workspace(user, ws_id, name, via_service):
    ws = await db.load_workspace(ws_id)
    if via_service:
        await require_service_write(user, ws)
    else:
        await require_workspace_admin(user, ws)
    await db.query("UPDATE workspaces SET name = $1 WHERE id = $2", [name, ws.id])
