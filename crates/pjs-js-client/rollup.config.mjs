import typescript from '@rollup/plugin-typescript';
import { nodeResolve } from '@rollup/plugin-node-resolve';
import { readFileSync } from 'node:fs';

const { version } = JSON.parse(readFileSync(new URL('./package.json', import.meta.url), 'utf8'));

const injectVersion = {
  name: 'inject-version',
  transform(code) {
    return code.includes('__PJS_VERSION__')
      ? { code: code.replaceAll('__PJS_VERSION__', JSON.stringify(version)), map: null }
      : null;
  }
};

// Only the ESM bundle may mention `import.meta`; it lets Node resolve packages without `require`.
const injectModuleUrl = {
  name: 'inject-module-url',
  transform(code, id) {
    return id.endsWith('wasm-loader.ts')
      ? { code: code.replaceAll('__PJS_MODULE_URL__', 'import.meta.url'), map: null }
      : null;
  }
};

export default [
  // ES Modules build
  {
    input: 'src/index.ts',
    output: {
      file: 'dist/index.esm.js',
      format: 'es',
      sourcemap: true,
      inlineDynamicImports: true
    },
    plugins: [
      nodeResolve(),
      typescript({
        tsconfig: './tsconfig.build.json',
        declarationDir: 'dist'
      }),
      injectVersion,
      injectModuleUrl
    ],
    external: ['ws']
  },
  // CommonJS build
  {
    input: 'src/index.ts',
    output: {
      file: 'dist/index.js',
      format: 'cjs',
      sourcemap: true,
      exports: 'named',
      inlineDynamicImports: true
    },
    plugins: [
      nodeResolve(),
      typescript({
        tsconfig: './tsconfig.build.json',
        declaration: false,
        declarationMap: false
      }),
      injectVersion
    ],
    external: ['ws']
  },
  // UMD build for browsers
  {
    input: 'src/index.ts',
    output: {
      file: 'dist/index.umd.js',
      format: 'umd',
      name: 'PJS',
      sourcemap: true,
      globals: {
        'ws': 'WebSocket'
      },
      inlineDynamicImports: true
    },
    plugins: [
      nodeResolve(),
      typescript({
        tsconfig: './tsconfig.build.json',
        declaration: false,
        declarationMap: false
      }),
      injectVersion
    ],
    external: ['ws']
  }
];