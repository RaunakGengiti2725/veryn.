// Cases 1 and 2: GET parameter and POST. Case 5: ambiguous GET. Case 9: mounted router.
import express from "express";
const app = express();
const router = express.Router();
app.get("/docs/:id", read);
app.post("/docs", create);
app.get("/docs/new", latest);
router.get("/local", local);
