# Case 8: neither the decorator nor the cache comes from a supported framework.
app = Local()
@app.get("/docs")
def read(): pass
cache.get("/docs")
