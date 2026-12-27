/**
 * Regression test for #1018: `wasm-pack build --dev` ends the glue with a second
 * `export { ... }` list, which the Node loader left in the evaluated source.
 */

import { describe, expect, test } from '@jest/globals';
import { evaluateEsmGlueAsCjs } from '../../src/utils/wasm-loader.js';

const DECLARATIONS = `
/* export { commented as out }; is not a statement */
export class Parser {}
export function version() { return '1'; }
let wasm = 'instance';
function initSync() {}
async function __wbg_init() {}
`;

const evaluate = (source: string): Record<string, unknown> =>
  evaluateEsmGlueAsCjs(source, '/pkg/glue.js', '/pkg', 'file:///pkg/glue.js', require);

describe('evaluateEsmGlueAsCjs', () => {
  test.each([
    ['release', 'export { initSync, __wbg_init as default };\n', []],
    ['debug', 'export { initSync, __wbg_init as default };\n\nexport { wasm as __wasm }\n', ['__wasm']]
  ])('exports every name of a %s glue', (_, lists, extra) => {
    const exports = evaluate(DECLARATIONS + lists);

    expect(Object.keys(exports).sort()).toEqual(['Parser', 'default', 'initSync', 'version', ...extra].sort());
  });

  test('rejects a module without an export list', () => {
    expect(() => evaluate(DECLARATIONS)).toThrow('no "export { ... }" statement');
  });
});
