from docflow.auth import require_workspace_admin
from docflow.db import db


async def update_workspace(user, first, second, name):
    ws = await db.load_workspace(first)
    await require_workspace_admin(user, ws)
    ws = await db.load_workspace(second)
    await db.query("UPDATE workspaces SET name = $1 WHERE id = $2", [name, ws.id])
