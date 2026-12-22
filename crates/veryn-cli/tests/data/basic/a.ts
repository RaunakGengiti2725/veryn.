import { check, load, save } from "./b";

export function saveOther(user, item, other) {
  check(user, item);
  save(other);
}

export async function saveItem(user, id) { const item = await load(id);
  check(user, item);
  save(item);
}

export function saveUnknown(user, item, handlers, key) {
  handlers[key](user, item);
  save(item);
}
