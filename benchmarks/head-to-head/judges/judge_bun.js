// Second judge for TypeScript and JavaScript: which file would Bun load? Nothing is run or installed.
// usage: bun --no-install judge_bun.js <linked copy> <rows of judge_ts.cjs> <out.tsv>
// Adds one column to each row: the file, or "-" if Bun finds none. It follows the names that judge_ts.cjs found and does not
// look for imports of its own, so it never confirms that an import is there, only where it leads.
import { readFileSync, writeFileSync, realpathSync } from "fs";
import { dirname, join, relative } from "path";
const jobs = process.argv[2] === "--list" ? readFileSync(process.argv[3], "utf8").split("\n").filter(Boolean).map((l) => l.split("\t")) : [process.argv.slice(2, 5)];
let hits = 0, count = 0;
for (const [folder, rows, out] of jobs) {
const root = realpathSync(folder);
const lines = readFileSync(rows, "utf8").split("\n").filter(Boolean).map((row) => {
  const [from, , , , , spec, status] = row.split("\t");
  let to = "-";
  if (status !== "dynamic") try {
    const inside = relative(root, realpathSync(Bun.resolveSync(spec.replace(/[?#].*$/, ""), join(root, dirname(from)))));
    if (!inside.startsWith("..") && !inside.startsWith("/")) { to = inside; hits++; }
  } catch {}
  return `${row}\t${to}`;
});
writeFileSync(out, lines.join("\n") + "\n", { flag: "wx" });
count += lines.length;
}
console.log(`Bun ${Bun.version}: ${hits} of ${count} lead to a file here`);
