/**
 * @jest-environment node
 *
 * Acceptance tests for the published build: #866 (self-contained bundles),
 * #822 (`VERSION` follows package.json) and #837 (package contents).
 * The package is built in a temporary copy, so `dist/` of the checkout is untouched.
 */

import { afterAll, beforeAll, describe, expect, test } from '@jest/globals';
import { execFileSync } from 'node:child_process';
import { cpSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { runInNewContext } from 'node:vm';
import { VERSION } from '../../src/index.js';

const packageDir = resolve(process.cwd());
const BUILD_VERSION = '9.8.7-acceptance.1';
const EVENTS_IMPORT = /(from\s*|require\(\s*|import\(\s*)['"](node:)?events['"]/;

function readPackageVersion(): string {
  return (JSON.parse(readFileSync(join(packageDir, 'package.json'), 'utf8')) as { version: string }).version;
}

let buildDir: string;
const built = (file: string): string => readFileSync(join(buildDir, 'dist', file), 'utf8');

beforeAll(() => {
  buildDir = mkdtempSync(join(tmpdir(), 'pjs-client-build-'));
  for (const entry of readdirSync(packageDir)) {
    if (['node_modules', 'dist', 'coverage'].includes(entry)) continue;
    const source = join(packageDir, entry);
    cpSync(source, join(buildDir, entry), { recursive: statSync(source).isDirectory() });
  }
  symlinkSync(join(packageDir, 'node_modules'), join(buildDir, 'node_modules'), 'dir');

  // The release workflow rewrites the version before building.
  const manifest = JSON.parse(readFileSync(join(buildDir, 'package.json'), 'utf8')) as Record<string, unknown>;
  manifest.version = BUILD_VERSION;
  writeFileSync(join(buildDir, 'package.json'), JSON.stringify(manifest, null, 2));

  execFileSync(process.execPath, [join(buildDir, 'node_modules/rollup/dist/bin/rollup'), '-c'], {
    cwd: buildDir,
    stdio: 'pipe'
  });
}, 180_000);

afterAll(() => {
  rmSync(buildDir, { recursive: true, force: true });
});

describe('browser bundles (#866)', () => {
  test('the UMD bundle loads without require and defines PJS', () => {
    const sandbox: Record<string, unknown> = { console, TextDecoder, TextEncoder, URL, AbortController, AbortSignal };
    sandbox.self = sandbox;

    runInNewContext(built('index.umd.js'), sandbox);

    expect(typeof (sandbox.PJS as { PJSClient?: unknown } | undefined)?.PJSClient).toBe('function');
  });

  test.each(['index.esm.js', 'index.js', 'index.umd.js'])('%s does not import events', (file) => {
    expect(EVENTS_IMPORT.test(built(file))).toBe(false);
  });
});

describe('VERSION (#822)', () => {
  test('the source constant equals the package.json version', () => {
    expect(VERSION).toBe(readPackageVersion());
  });

  test('the built constant equals the version being built', () => {
    const printed = execFileSync(
      process.execPath,
      ['-e', "process.stdout.write(require('./dist/index.js').VERSION)"],
      { cwd: buildDir, encoding: 'utf8' }
    );

    expect(printed).toBe(BUILD_VERSION);
  });

  test('the release workflow rewrites package metadata before it builds @pjson/node', () => {
    const workflow = readFileSync(join(packageDir, '../../.github/workflows/release.yml'), 'utf8');
    const job = workflow.slice(workflow.indexOf('\n  publish-node:'), workflow.indexOf('\n  github-release:'));
    const sync = job.indexOf('name: Sync package metadata');
    const build = job.indexOf('run: npm run build');

    expect(sync).toBeGreaterThan(-1);
    expect(build).toBeGreaterThan(sync);
  });
});

describe('package contents (#837)', () => {
  test('the tarball holds one declaration tree and no tests', () => {
    const output = execFileSync('npm', ['pack', '--dry-run', '--json', '--ignore-scripts'], {
      cwd: buildDir,
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'ignore']
    });
    const [pack] = JSON.parse(output) as Array<{ files: Array<{ path: string }> }>;
    const paths = pack.files.map((file) => file.path);

    expect(paths).toContain('dist/index.d.ts');
    expect(paths).toContain('dist/core/client.d.ts');
    expect(paths.filter((path) => /^dist\/(tests|src)\//.test(path))).toEqual([]);
  });
});
