from docflow.auth import admin
from docflow.store.db import publish


async def run(u, ws, xs):
    admin(u, ws.id)
    publish(*xs)
