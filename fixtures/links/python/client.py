# Cases 1-2: GET parameter and POST. Cases 3-5: wrong method, wrong path, ambiguous.
# Cases 6-7: dynamic path and dynamic method. The last client cannot match a literal.
import requests
import httpx
requests.get(f"http://svc.invalid/docs/{key}?view=short")
httpx.post("/docs")
requests.post("/docs/1")
requests.get("/missing")
httpx.get("/docs/new")
requests.get(url)
requests.request(method, "/docs")
requests.get(f"/{key}")
