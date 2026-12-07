/**
 * @jest-environment node
 *
 * Acceptance test for #879: the WASM transport and `createPJSClient` load from
 * the built package, in both the CommonJS and the ESM bundle.
 */

import { afterAll, beforeAll, describe, expect, test } from '@jest/globals';
import { execFileSync } from 'node:child_process';
import { cpSync, mkdtempSync, readdirSync, rmSync, statSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

const packageDir = resolve(process.cwd());
let buildDir: string;

beforeAll(() => {
  buildDir = mkdtempSync(join(tmpdir(), 'pjs-client-load-'));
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
}, 180_000);

afterAll(() => {
  rmSync(buildDir, { recursive: true, force: true });
});

const USE = `
const config = { baseUrl: 'http://localhost:3000', transport: pjs.TransportType.WASM };
new pjs.PJSClient(config);
pjs.createPJSClient(config);
`;

describe('built package', () => {
  test.each([
    ['CommonJS', 'load.cjs', `const pjs = require('./dist/index.js');`],
    ['ESM', 'load.mjs', `import * as pjs from './dist/index.esm.js';`]
  ])('constructs the WASM transport from the %s bundle', (_, file, load) => {
    writeFileSync(join(buildDir, file), `${load}\n${USE}`);

    expect(() => execFileSync(process.execPath, [file], { cwd: buildDir, stdio: 'pipe' })).not.toThrow();
  });
});
