from fakelib import require_service_write, require_workspace_admin
from dblib import db


async def update_workspace(user, ws, name, via_service):
    if via_service:
        await require_service_write(user, ws)
    else:
        await require_workspace_admin(user, ws)
    await db.query("UPDATE workspaces SET name = $1 WHERE id = $2", [name, ws.id])
