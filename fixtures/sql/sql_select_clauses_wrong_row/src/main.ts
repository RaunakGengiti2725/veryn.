import { reader } from "./auth";
import { query } from "./db";

export async function readWrongRow(u, docId, otherId) {
  reader(u, docId);
  await query("SELECT * FROM documents WHERE id = $1 AND NOT deleted ORDER BY created_at LIMIT 1", [otherId]);
}
