from docflow.auth import admin
from docflow.store.db import load, publish

async def run(u, ws_id):
    ws = await load(ws_id)
    admin(u, ws)
    publish(ws)
