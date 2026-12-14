from docflow.auth import admin
from docflow.store.db import publish


async def run(u, ws):
    admin(u, ws.id)
    publish(ws.id)
