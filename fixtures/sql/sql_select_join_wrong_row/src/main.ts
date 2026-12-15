import { requirePublisher } from "./auth";
import { query } from "./db";

export async function readWrongRow(u, docId, otherId) {
  requirePublisher(u, docId);
  await query("SELECT d.title, u.name FROM documents d JOIN users u ON u.id = d.owner_id WHERE d.id = $1", [otherId]);
}
