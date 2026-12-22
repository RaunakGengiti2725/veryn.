// Inert declarations. The analysis reads these bytes and never executes them.
export function check(user, item) {}
export function save(item) {}
export async function load(id) { return { id }; }
