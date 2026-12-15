from docflow.auth import require_workspace_admin
from docflow.db import db


async def update_workspace(user, ws, name, body):
    await require_workspace_admin(user, ws)
    await db.query("UPDATE workspaces SET name = $1 WHERE id = $2", [name, body.target_id])
