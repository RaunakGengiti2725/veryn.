from docflow.auth import require_publisher
from docflow.store import publish
def B(u, w):
    C(u, w)

def C(u, w):
    publish(w)
    run(u, w)

def run(u, w):
    require_publisher(u, w)
    B(u, w)
