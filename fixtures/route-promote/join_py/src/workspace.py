from authlib import require_service_write, require_workspace_admin
from dblib import db


async def update_workspace(user, id, name, via_service):
    if via_service:
        await require_service_write(user, id)
    else:
        await require_workspace_admin(user, id)
    await db.query("UPDATE workspaces SET name = $1 WHERE id = $2", [name, id])
