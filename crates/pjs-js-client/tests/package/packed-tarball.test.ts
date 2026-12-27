/**
 * @jest-environment node
 *
 * Regression tests for #879 against the packed tarball, so `package.json`
 * `files` and entry points are covered, not only the rollup output.
 */

import { afterAll, beforeAll, describe, expect, test } from '@jest/globals';
import { execFileSync } from 'node:child_process';
import { cpSync, mkdirSync, mkdtempSync, readdirSync, rmSync, statSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { describeWasmPkg } from '../integration/wasm-pkg.js';

const packageDir = resolve(process.cwd());
let workDir: string;
let consumerDir: string;

const BUNDLES = [
  ['CommonJS', 'load.cjs', `const pjs = require('@pjs/client');`],
  ['ESM', 'load.mjs', `import * as pjs from '@pjs/client';`]
];

function run(file: string, source: string): string {
  writeFileSync(join(consumerDir, file), source);
  return execFileSync(process.execPath, [file], { cwd: consumerDir, encoding: 'utf8', stdio: 'pipe' });
}

beforeAll(() => {
  workDir = mkdtempSync(join(tmpdir(), 'pjs-client-pack-'));
  const buildDir = join(workDir, 'build');
  mkdirSync(buildDir);
  for (const entry of readdirSync(packageDir)) {
    if (['node_modules', 'dist', 'coverage'].includes(entry)) continue;
    const source = join(packageDir, entry);
    cpSync(source, join(buildDir, entry), { recursive: statSync(source).isDirectory() });
  }
  symlinkSync(join(packageDir, 'node_modules'), join(buildDir, 'node_modules'), 'dir');
  execFileSync(process.execPath, [join(buildDir, 'node_modules/rollup/dist/bin/rollup'), '-c'], {
    cwd: buildDir,
    stdio: 'pipe'
  });
  const [{ filename }] = JSON.parse(
    execFileSync('npm', ['pack', '--json', '--ignore-scripts', '--pack-destination', workDir], {
      cwd: buildDir,
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'ignore']
    })
  ) as Array<{ filename: string }>;

  // Unpacked by hand: `npm install` would need the registry for the optional dependencies.
  consumerDir = join(workDir, 'consumer');
  const installDir = join(consumerDir, 'node_modules/@pjs/client');
  mkdirSync(installDir, { recursive: true });
  execFileSync('tar', ['-xzf', join(workDir, filename), '-C', installDir, '--strip-components=1']);
  symlinkSync(join(packageDir, 'node_modules/pjs-wasm'), join(consumerDir, 'node_modules/pjs-wasm'), 'dir');
}, 180_000);

afterAll(() => {
  rmSync(workDir, { recursive: true, force: true });
});

describe('packed tarball', () => {
  test.each(BUNDLES)('constructs the WASM transport and createPJSClient from %s', (_, file, load) => {
    const use = `
const config = { baseUrl: 'wasm://local', transport: pjs.TransportType.WASM };
new pjs.PJSClient(config);
pjs.createPJSClient(config);
`;

    expect(() => run(file, `${load}\n${use}`)).not.toThrow();
  });
});

// #910: without an `exports` map Node ignored `module` and gave ESM importers the CommonJS bundle.
describe('package entry points', () => {
  test('import resolves to the ESM bundle and require to the CommonJS one', () => {
    const printed = run(
      'resolve.mjs',
      `import { createRequire } from 'node:module';
const require = createRequire(import.meta.url);
process.stdout.write(JSON.stringify([
  import.meta.resolve('@pjs/client'),
  require.resolve('@pjs/client'),
  require('@pjs/client/package.json').name
]));
`
    );
    const [esm, cjs, name] = JSON.parse(printed) as string[];

    expect(esm).toMatch(/dist\/index\.mjs$/);
    expect(cjs).toMatch(/dist\/index\.js$/);
    expect(name).toBe('@pjs/client');
  });

  test('files outside the map cannot be imported', () => {
    expect(() => run('deep.cjs', `require('@pjs/client/dist/index.js');`)).toThrow('ERR_PACKAGE_PATH_NOT_EXPORTED');
  });
});

describeWasmPkg('packed tarball with pjs-wasm installed', () => {
  test.each(BUNDLES)('streams through the WASM transport from %s', (_, file, load) => {
    const use = `
(async () => {
  const client = new pjs.PJSClient({ baseUrl: 'wasm://local', transport: pjs.TransportType.WASM });
  process.stdout.write(JSON.stringify(await client.stream('/', { data: { id: 1 } })));
  await client.disconnect();
})().catch((error) => {
  console.error(error);
  process.exit(1);
});
`;

    expect(JSON.parse(run(file, `${load}\n${use}`))).toEqual({ id: 1 });
  });
});
