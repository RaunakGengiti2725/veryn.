import { admin } from "./auth";
import { query } from "./db";

export async function lookup(u, slug, other) {
  admin(u, other);
  await query("SELECT title FROM plans WHERE slug = $1", [slug]);
}
