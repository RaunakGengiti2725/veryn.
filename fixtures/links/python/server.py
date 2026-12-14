# Cases 1 and 2: GET parameter and POST. Case 5: ambiguous GET. Case 9: mounted router.
from fastapi import FastAPI, APIRouter
app = FastAPI()
router = APIRouter()
@app.get("/docs/{id}")
def read(): pass
@app.post("/docs")
def create(): pass
@app.get("/docs/new")
def latest(): pass
@router.get("/local")
def local(): pass
