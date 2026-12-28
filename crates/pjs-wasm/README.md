# PJS WASM - WebAssembly Bindings for Priority JSON Streaming

[![npm](https://img.shields.io/npm/v/@pjson/wasm?label=%40pjson%2Fwasm)](https://www.npmjs.com/package/@pjson/wasm)
[![Bundle Size](https://img.shields.io/bundlephobia/minzip/@pjson/wasm)](https://bundlephobia.com/package/@pjson/wasm)
[![License](https://img.shields.io/crates/l/pjson-rs)](https://github.com/bug-ops/pjs#license)

WebAssembly bindings for the PJS (Priority JSON Streaming) protocol, enabling high-performance JSON parsing and streaming in web browsers and Node.js environments.

**Note:** This package is part of the [PJS workspace](https://github.com/bug-ops/pjs). For Rust usage, see the main `pjson-rs` crate.

## Overview

`pjs-wasm` provides a JavaScript-friendly interface to the core PJS domain logic. It's compiled to WebAssembly for optimal performance while maintaining compatibility with web standards.

## Features

- **JSON parsing** that returns the same values as `JSON.parse`
- **Priority-based streaming** with a callback API (`PriorityStream`) and batch frame generation (`PjsParser.generateFrames`)
- **Security limits** - configurable bounds on input size, depth and cardinality
- **Compact bundle** - release builds are shrunk with `wasm-opt -Os` (see [Bundle Size](#bundle-size))
- **Full TypeScript support** - TypeScript definitions generated automatically

## Installation

### Using npm

```bash
npm install @pjson/wasm
```

`@pjson/wasm` is the `web` target build. In browsers and bundlers, call `await init()` once before you use any export. In Node.js, hand `init` the bytes of the `.wasm` file:

```javascript
// main.mjs
import { readFile } from 'node:fs/promises';
import init, { PjsParser } from '@pjson/wasm';

const wasm = new URL(import.meta.resolve('@pjson/wasm/pjs_wasm_bg.wasm'));
await init({ module_or_path: await readFile(wasm) });

console.log(new PjsParser().parse('{"id": 1}')); // { id: 1 }
```

[`@pjson/node`](https://www.npmjs.com/package/@pjson/node) is a different package: the TypeScript client for PJS servers, not a Node.js build of these bindings.

### Using wasm-pack (for development)

```bash
# Build for web (bundler target)
wasm-pack build --target web

# Build for Node.js
wasm-pack build --target nodejs

# Build for bundler (webpack, rollup, etc.)
wasm-pack build --target bundler
```

## Usage

### Basic Parsing

```javascript
import init, { PjsParser, version } from '@pjson/wasm';

await init();

// Check version
console.log(`Using PJS WASM version: ${version()}`);

// Create parser instance
const parser = new PjsParser();

// Parse JSON
const jsonString = '{"name": "Alice", "age": 30, "city": "NYC"}';
try {
    const result = parser.parse(jsonString);
    console.log(result);
} catch (error) {
    console.error('Parse error:', error);
}
```

### In Browser (ES Modules)

```html
<!DOCTYPE html>
<html>
<head>
    <meta charset="UTF-8">
    <title>PJS WASM Demo</title>
</head>
<body>
    <script type="module">
        import init, { PjsParser, version } from './pkg/pjs_wasm.js';

        async function run() {
            // Initialize WASM module
            await init();

            console.log(`PJS WASM ${version()}`);

            const parser = new PjsParser();
            const data = parser.parse('{"message": "Hello from WASM!"}');
            console.log(data);
        }

        run();
    </script>
</body>
</html>
```

### With TypeScript

```typescript
import init, { PjsParser } from '@pjson/wasm';

await init();

const parser: PjsParser = new PjsParser();

try {
    const result = parser.parse('{"key": "value"}');
    console.log(result);
} catch (error) {
    console.error('Failed to parse:', error);
}
```

## API Reference

### `PjsParser`

Main parser class for JSON parsing.

#### Constructor

```javascript
const parser = new PjsParser();
```

#### Methods

##### `parse(jsonStr: string): any`

Parse a JSON string and return the parsed object.

**Parameters:**

- `jsonStr` - The JSON string to parse

**Returns:**

- The value `JSON.parse` yields for the same document: plain objects and arrays, so property access, `Object.keys` and `JSON.stringify` work as usual

Numbers follow `JSON.parse` too. An integer beyond 2^53 (`Number.MAX_SAFE_INTEGER`) becomes the nearest double, without an error. Send such identifiers as strings if every digit matters. The same applies to the values `generateFrames` returns.

**Throws:**

- Error if the JSON is invalid

**Example:**

```javascript
const parser = new PjsParser();
const data = parser.parse('{"id": 1, "name": "test"}');
```

##### `version(): string` (static)

Get the parser version.

**Returns:**

- Version string

**Example:**

```javascript
const v = PjsParser.version();
console.log(v); // e.g. "0.11.0"
```

##### `generateFrames(jsonStr: string, minPriority: number): Frame[]`

Generate priority-based frames from JSON data.

**Parameters:**

- `jsonStr` - The JSON string to convert to frames
- `minPriority` - Minimum priority threshold (1-255)

**Returns:**

- A skeleton frame, one patch frame per priority level (highest first), then a complete frame
- Each value is delivered once. A value below `minPriority` is absent from both the patches and the skeleton, including a non-object root

**Throws:**

- Error if JSON is invalid or priority is out of range

**Example:**

```javascript
const parser = new PjsParser();
const frames = parser.generateFrames('{"id": 1, "name": "Alice"}', 50);
// Returns: [skeleton, critical_patches, high_patches, complete]
```

##### `withConfig(config: PriorityConfigBuilder): PjsParser` (static)

Create a parser with custom priority configuration. `config` is taken by reference, so the same `PriorityConfigBuilder` instance can also be applied to a `PriorityStream` via its own `withConfig`.

**Parameters:**

- `config` - Priority configuration builder

**Returns:**

- New parser instance with custom configuration

**Example:**

```javascript
const config = new PriorityConfigBuilder()
    .addCriticalField('user_id');
const parser = PjsParser.withConfig(config);
const stream = PriorityStream.withConfig(config);
```

### `version(): string`

Get the WASM module version.

**Returns:**

- Version string

**Example:**

```javascript
import { version } from '@pjson/wasm';
console.log(version()); // e.g. "0.11.0"
```

## Security Limits

`SecurityConfig` bounds JSON input size, nesting depth, array element count, and object key count to prevent DoS via oversized or maliciously crafted payloads. All limits are enforced during parsing, not just checked against the raw input size.

`withSecurityConfig` and `setSecurityConfig` accept the config by reference, so one `SecurityConfig` instance can be shared across a `PjsParser` and a `PriorityStream` (the `setMax*` builder methods still consume and return a new instance, as usual — build the config fully before sharing it).

```javascript
import { PjsParser, PriorityStream, SecurityConfig } from '@pjson/wasm';

const security = new SecurityConfig()
    .setMaxJsonSize(5 * 1024 * 1024)  // 5 MB
    .setMaxDepth(32)                   // 32 levels
    .setMaxArrayElements(1000)         // per array, at every nesting level
    .setMaxObjectKeys(1000);           // per object, at every nesting level

const parser = PjsParser.withSecurityConfig(security);

const stream = new PriorityStream();
stream.setSecurityConfig(security);
```

**Default limits:**

- Max JSON size: 10 MB
- Max nesting depth: 64 levels
- Max array elements per level: 10,000
- Max object keys per level: 10,000

## Building from Source

### Prerequisites

**Warning:** Building from source requires Rust **1.89** or newer (MSRV, checked in CI).

- Rust toolchain 1.89+: `rustup install stable`
- wasm-pack: `cargo install wasm-pack`

### Build Commands

```bash
# Development build
wasm-pack build

# Release build (optimized for size)
wasm-pack build --release

# Build for specific target
wasm-pack build --target web --release
wasm-pack build --target nodejs --release
wasm-pack build --target bundler --release
```

### Testing

```bash
# Run Rust tests
cargo test

# Run WASM tests in Node.js, as CI does (from the repository root)
wasm-pack test --node crates/pjs-wasm
```

## Performance Considerations

### Bundle Size

A release build uses the workspace release profile (`opt-level = 3`, fat LTO) and then shrinks the binary with `wasm-opt -Os`.

The `.wasm` file of a 0.11.0 `web` release build measures:

- **Uncompressed**: about 326 KB
- **Gzip compressed**: about 127 KB
- **Brotli compressed**: about 101 KB

### Parser Selection

**Note:** This WASM build uses `serde_json` instead of `sonic-rs` (used in native builds) because `sonic-rs` is not WASM-compatible. While slightly slower, `serde_json` provides excellent performance and full WASM support.

## Architecture

`pjs-wasm` is built on top of `pjs-domain`, a pure Rust domain layer with:

- Zero external I/O dependencies
- WASM-compatible error types
- Clean architecture principles
- Full test coverage

```text
pjs-wasm (WebAssembly bindings)
    ↓
pjs-domain (Pure domain logic)
    ↓
Value objects, entities, services
```

## Browser Compatibility

Requires browsers with WebAssembly support:

- Chrome/Edge 57+
- Firefox 52+
- Safari 11+
- Node.js 8+

## License

Licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](https://github.com/bug-ops/pjs/blob/main/LICENSE-APACHE))
- MIT license ([LICENSE-MIT](https://github.com/bug-ops/pjs/blob/main/LICENSE-MIT))

at your option.

## Contributing

Contributions are welcome! Please read the [Contributing Guide](../../CONTRIBUTING.md) first.

## Links

- [PJS GitHub Repository](https://github.com/bug-ops/pjs)
- [PJS Specification](../../docs/architecture/SPECIFICATION.md)
- [API Documentation](https://docs.rs/pjson-rs)
- [wasm-bindgen Documentation](https://rustwasm.github.io/docs/wasm-bindgen/)

## Advanced Features

### Priority-Based Frame Generation

Generate priority-ordered frames from JSON data:

```javascript
import { PjsParser, PriorityConstants } from '@pjson/wasm';

const parser = new PjsParser();

// Generate frames ordered by priority
const frames = parser.generateFrames(
    JSON.stringify({
        id: 1,
        name: "Alice",
        bio: "Software developer",
        analytics: { views: 1000 }
    }),
    PriorityConstants.MEDIUM  // Minimum priority threshold
);

// Frames are ordered: skeleton → critical → high → medium → complete
```

### Priority Constants

```javascript
import { PriorityConstants } from '@pjson/wasm';

PriorityConstants.CRITICAL    // 100 - Essential data (IDs, status)
PriorityConstants.HIGH        // 80  - Important visible data (names, titles)
PriorityConstants.MEDIUM      // 50  - Regular content
PriorityConstants.LOW         // 25  - Supplementary data
PriorityConstants.BACKGROUND  // 10  - Analytics, logs
```

### Custom Priority Configuration

Customize which fields receive which priorities:

```javascript
import { PjsParser, PriorityConfigBuilder, PriorityConstants } from '@pjson/wasm';

const config = new PriorityConfigBuilder()
    .addCriticalField('user_id')
    .addCriticalField('session_id')
    .addHighField('display_name')
    .addHighField('email')
    .addLowPattern('debug')           // Fields containing "debug" → low priority
    .addBackgroundPattern('trace')    // Fields containing "trace" → background priority
    .setLargeArrayThreshold(200)      // Arrays >200 elements → background priority
    .setLargeStringThreshold(5000);   // Strings >5000 chars → low priority

const parser = PjsParser.withConfig(config);

const frames = parser.generateFrames(
    JSON.stringify({ user_id: 123, display_name: "Alice" }),
    PriorityConstants.LOW
);
```

### Progressive Rendering Example

`generateFrames` returns frame objects with `frame_type` (`"Skeleton"`, `"Patch"`, `"Complete"` or `"Error"`), `priority`, `sequence` and a structured `payload`. A patch frame's `payload` is `{ patches: [{ path, operation: "set", value }] }`. Frames are plain objects.

```javascript
const parser = new PjsParser();
const frames = parser.generateFrames(jsonData, PriorityConstants.MEDIUM);

for (const frame of frames) {
    switch (frame.frame_type) {
        case 'Skeleton':
            renderLoadingSkeleton(frame.payload);
            break;
        case 'Patch':
            for (const { path, value } of frame.payload.patches) {
                applyPatch(path, value);
            }
            break;
        case 'Complete':
            finalizeRendering();
            break;
    }
}
```

### Callback Streaming with `PriorityStream`

`PriorityStream` delivers the same frames through callbacks. Unlike `generateFrames`, each frame it delivers is a `FrameData` object with a lowercase `type`, a numeric `sequence`, a `priority` and a `payload` that is a JSON string.

```javascript
import init, { PriorityStream, PriorityConstants } from '@pjson/wasm';

await init();

const stream = new PriorityStream();
stream.setMinPriority(PriorityConstants.MEDIUM);

stream.onFrame((frame) => {
    console.log(frame.type, frame.priority, JSON.parse(frame.payload));
});
stream.onComplete((stats) => {
    console.log(`${stats.totalFrames} frames, ${stats.patchFrames} patches in ${stats.durationMs} ms`);
});
stream.onError((message) => console.error(message));

stream.start('{"id": 1, "name": "Alice", "bio": "Software developer"}');
```

`start` is synchronous: every callback runs before it returns. An exception thrown by a callback stops delivery and is re-thrown by `start`. `onError` receives the message of a failure of the stream itself (invalid JSON, a security limit), which `start` then throws as well. Call `free()` only after `start` has returned, never from inside a callback.

## Roadmap

- [ ] WebSocket streaming transport in WASM bindings
- [ ] Compression support in WASM bindings
- [ ] Worker thread support for heavy parsing
