// Stand-in for the veryn binary in runner tests. The first argument picks the behaviour.
const [mode, ...rest] = process.argv.slice(2);
if (mode === 'ok') {
  process.stdout.write(JSON.stringify({ args: rest }));
} else if (mode === 'fail') {
  process.stderr.write('veryn: no policy.toml');
  process.exitCode = 3;
} else if (mode === 'hang') {
  // The optional argument is a file to record the process id in.
  if (rest[0]) require('node:fs').writeFileSync(rest[0], String(process.pid));
  setInterval(() => {}, 1000);
} else if (mode === 'big') {
  const block = 'x'.repeat(64 * 1024);
  const more = () => {
    while (process.stdout.write(block));
    process.stdout.once('drain', more);
  };
  more();
}
