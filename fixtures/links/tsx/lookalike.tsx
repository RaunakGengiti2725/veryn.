// Case 8: these names refer to local functions and objects.
import express from "other";
const app = express();
app.get("/docs", read);
function fetch(url) {}
fetch("/docs");
map.get("/docs");
