import { query } from "./db";

export async function lookup(u, slug) {
  await query("SELECT id, name FROM ref_items WHERE slug = $1", [slug]);
}
