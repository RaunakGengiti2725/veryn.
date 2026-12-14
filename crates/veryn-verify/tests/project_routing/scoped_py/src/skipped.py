from docflow.auth import admin
from docflow.store.db import publish


async def run(u, ws, flag):
    if flag:
        admin(u, ws.id)
    publish(ws.id)
