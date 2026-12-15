from docflow.auth import require_login
from docflow.db import db


async def update_workspace(user, ws, name):
    await require_login(user)
    await db.query("UPDATE workspaces SET name = $1 WHERE id = $2", [name, ws.id])
