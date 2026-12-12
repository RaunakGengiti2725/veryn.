import { check, save } from "./b";

export function saveOther(user, item, other) {
  check(user, item);
  save(other);
}

export function saveItem(user, item) {
  check(user, item);
  save(item);
}

export function saveUnknown(user, item, handlers, key) {
  handlers[key](user, item);
  save(item);
}
