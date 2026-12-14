// Cases 1-2: GET parameter and POST. Cases 3-5: wrong method, wrong path, ambiguous.
// Cases 6-7: dynamic path and dynamic method. The last client cannot match a literal.
import axios from "axios";

fetch(`http://svc.invalid/docs/${key}?view=short`);
axios.post("/docs");
fetch("/docs/1", { method: "POST" });
axios.get("/missing");
fetch("/docs/new");
axios.get(url);
fetch("/docs", { method });
fetch(`/${key}`);
