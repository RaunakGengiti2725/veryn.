import { requireItemOwner } from "./auth";
import { writeItem } from "./store";

export async function updateItem(user: string, itemId: string, label: string) {
  await requireItemOwner(user, itemId);
  await writeItem(itemId, label);
}
