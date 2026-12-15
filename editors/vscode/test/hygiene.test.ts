import assert from 'node:assert/strict';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { test } from 'node:test';

const ROOT = path.join(__dirname, '../..');

// Anything that could reach the outside world or report usage. Matched as whole words in code and comments alike.
const FORBIDDEN = /\b(https?|http2|net|tls|dgram|dns|fetch|XMLHttpRequest|WebSocket|EventSource|sendBeacon|undici)\b|telemetry/i;

function files(dir: string, ext: string): string[] {
  return fs.readdirSync(path.join(ROOT, dir)).filter((f) => f.endsWith(ext)).map((f) => path.join(ROOT, dir, f));
}

test('sources and built output use no network or telemetry API', () => {
  const scanned = [...files('src', '.ts'), ...files('out/src', '.js')];
  assert.ok(scanned.length >= 8, 'both the sources and the build must be scanned');
  for (const file of scanned) {
    fs.readFileSync(file, 'utf8').split('\n').forEach((line, i) => {
      assert.ok(!FORBIDDEN.test(line), `${path.relative(ROOT, file)}:${i + 1}: ${line.trim()}`);
    });
  }
});

test('the scan itself catches what it should', () => {
  for (const bad of ["require('node:http')", 'from "https"', "require('net')", 'fetch(url)', 'new WebSocket(u)', 'env.createTelemetryLogger', 'isTelemetryEnabled']) {
    assert.ok(FORBIDDEN.test(bad), bad);
  }
  for (const fine of ['internet', 'fetched', "require('node:fs')", 'spawn(binary, args)']) assert.ok(!FORBIDDEN.test(fine), fine);
});

test('imports are limited to the editor API, three Node built-ins and local files', () => {
  const allowed = new Set(['vscode', 'node:fs', 'node:path', 'node:child_process', './present', './report', './source']);
  for (const file of files('src', '.ts')) {
    for (const m of fs.readFileSync(file, 'utf8').matchAll(/(?:from|require\()\s*['"]([^'"]+)['"]/g)) {
      assert.ok(allowed.has(m[1] as string), `${path.basename(file)} imports ${m[1]}`);
    }
  }
});

test('the manifest has no runtime dependency, exact dev pins and the trust settings', () => {
  const manifest = JSON.parse(fs.readFileSync(path.join(ROOT, 'package.json'), 'utf8'));
  assert.equal(manifest.dependencies, undefined);
  assert.equal(manifest.private, true);
  for (const [name, version] of Object.entries(manifest.devDependencies)) {
    assert.match(String(version), /^\d+\.\d+\.\d+$/, name);
  }
  assert.equal(manifest.contributes.configuration.properties['veryn.binaryPath'].scope, 'machine');
  const trust = manifest.capabilities.untrustedWorkspaces;
  assert.equal(trust.supported, 'limited');
  assert.ok(trust.restrictedConfigurations.includes('veryn.binaryPath'));
  assert.ok(trust.restrictedConfigurations.includes('veryn.runOnSave'));
});

test('the extension starts only where veryn is used, and states the Node version for development', () => {
  const manifest = JSON.parse(fs.readFileSync(path.join(ROOT, 'package.json'), 'utf8'));
  assert.deepEqual(manifest.activationEvents, [
    'workspaceContains:policy.toml',
    'workspaceContains:veryn-report.json',
    'onCommand:veryn.refresh',
    'onCommand:veryn.run',
  ]);
  assert.equal(manifest.contributes.configuration.properties['veryn.reportPath'].default, 'veryn-report.json');
  assert.equal(manifest.engines.node, '>=20');
});

test('sources are plain ASCII, so no invisible character hides in a pattern', () => {
  for (const file of files('src', '.ts')) {
    assert.ok(/^[\t\n -~]*$/.test(fs.readFileSync(file, 'utf8')), path.basename(file));
  }
});
