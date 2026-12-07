# PJS WASM Browser Demo

Interactive browser demo showcasing priority-based JSON streaming with WebAssembly.

## Features

- 🚀 **WASM-Powered Parsing**: Uses Rust-based WASM module for high-performance JSON processing
- 🎯 **Priority-Based Streaming**: Automatically assigns priorities to JSON fields
- 📊 **Visual Frame Display**: See exactly how JSON is split into priority-ordered frames
- ⚡ **Performance Comparison**: Compare WASM vs Native JavaScript implementations
- 🎨 **Interactive UI**: Adjust priority thresholds and see results in real-time

## Quick Start

### 1. Build WASM Package

From the repository root:

```bash
cd crates/pjs-wasm
wasm-pack build --target web --release
```

This generates the `pkg/` directory with:
- `pjs_wasm.js` - JavaScript bindings
- `pjs_wasm_bg.wasm` - WebAssembly binary
- `pjs_wasm.d.ts` - TypeScript definitions

### 2. Copy WASM Package

```bash
cp -r pkg ../pjs-js-client/examples/browser-wasm/
cd ../pjs-js-client/examples/browser-wasm
```

### 3. Serve Locally

You need a local web server (WASM requires HTTPS or localhost):

**Option A: Using Python**
```bash
python3 -m http.server 8000
```

**Option B: Using Node.js (http-server)**
```bash
npm install -g http-server
http-server . -p 8000
```

**Option C: Using VS Code Live Server**
- Install "Live Server" extension
- Right-click on `index.html`
- Select "Open with Live Server"

### 4. Open in Browser

Navigate to: `http://localhost:8000`

## How It Works

### Priority Assignment

The WASM module ranks each leaf value. The field name, matched without regard to case, decides first:

| Level | Priority | Field names |
|-------|----------|-------------|
| **Critical** | 100 | `id`, `uuid`, `status`, `state`, `error`, `type`, `kind` |
| **High** | 80 | `name`, `title`, `label`, `email`, `username`, `description`, `message` |
| **Medium** | 50 | `content`, `body`, `value`, `data` |
| **Low** | 25 | `created_at`, `updated_at`, `version`, `metadata` |
| **Background** | 10 | `analytics`, `debug`, `trace`, `logs`, `history`, `comments`, `reviews` |

Any other value starts at 50 and is adjusted by depth (higher near the top) and by size (short strings rank higher; long strings and large arrays and objects rank lower). A name applies to the value stored under it, not to the leaves of an object under that name.

### Frame Generation

1. **Skeleton Frame** (Priority: CRITICAL) - JSON structure with null/empty values
2. **Patch Frames** (Various priorities) - Grouped by priority level, ordered descending
3. **Complete Frame** (Priority: CRITICAL) - End of stream signal

### Example Output

Input JSON:
```json
{
  "id": 1,
  "name": "Alice",
  "email": "alice@example.com",
  "bio": "Developer...",
  "analytics": {
    "views": 1000,
    "clicks": 50
  }
}
```

With threshold = MEDIUM (50):

```
Frame 0: Skeleton (100)
Frame 1: Patch - id (100)
Frame 2: Patch - name, email (80)
Frame 3: Patch - bio (75)
Frame 4: Patch - analytics.clicks, analytics.views (60)
Frame 5: Complete (100)
```

`bio` and the two counters are not in the name table, so depth and size rank them. A value below the threshold is absent from the skeleton and from the patches.

## Use Cases

### Progressive Loading

Show critical data first, load rest later:

```javascript
const frames = parser.generateFrames(json, PriorityConstants.HIGH);
// First frames contain id, name, email
// Render UI immediately with critical data
// Load remaining frames in background
```

### Bandwidth Optimization

Filter low-priority data on slow connections:

```javascript
if (connection.effectiveType === '3g') {
  threshold = PriorityConstants.MEDIUM; // Skip low-priority data
} else {
  threshold = PriorityConstants.BACKGROUND; // Load everything
}
```

### Real-Time Updates

Stream large JSON responses progressively:

```javascript
const frames = parser.generateFrames(largeJson, PriorityConstants.LOW);
frames.forEach((frame, index) => {
  setTimeout(() => updateUI(frame), index * 100);
});
```

## API Reference

### PjsParser

```javascript
import { PjsParser, PriorityConstants, PriorityConfigBuilder } from '@pjson/wasm';

// Basic usage
const parser = new PjsParser();
const frames = parser.generateFrames(jsonString, 50);

// Custom configuration
const config = new PriorityConfigBuilder()
    .addCriticalField('product_id')
    .addHighField('product_name')
    .addBackgroundPattern('recommendations');

const customParser = PjsParser.withConfig(config);
```

### Priority Constants

```javascript
PriorityConstants.CRITICAL    // 100
PriorityConstants.HIGH        // 80
PriorityConstants.MEDIUM      // 50
PriorityConstants.LOW         // 25
PriorityConstants.BACKGROUND  // 10
```

## Performance

The page times WASM frame generation against a JavaScript implementation on your machine, so you can compare them on your own payloads. Results depend on the browser and payload size; WASM adds a one-time initialization cost.

## Browser Compatibility

Works in all browsers with WebAssembly support:

- ✅ Chrome/Edge 57+
- ✅ Firefox 52+
- ✅ Safari 11+
- ✅ Opera 44+

## Troubleshooting

### WASM Failed to Load

**Problem**: "Failed to load WASM module"

**Solutions**:
- Ensure you're serving over HTTP(S), not `file://`
- Check that `pkg/` directory exists with WASM files
- Verify browser console for specific error messages

### CORS Errors

**Problem**: CORS policy blocking WASM

**Solution**: Use a local server (see Quick Start) instead of opening HTML directly

### Performance Issues

**Problem**: Slow frame generation

**Solutions**:
- Use WASM implementation (faster for large JSON)
- Increase priority threshold to generate fewer frames
- Check browser DevTools Performance tab

## Development

### Rebuild WASM After Changes

```bash
cd crates/pjs-wasm                        # from the repository root
cargo test --lib                          # Run tests
wasm-pack build --target web --release   # Build WASM
cp -r pkg ../pjs-js-client/examples/browser-wasm/
```

### Debug Mode

For development, use debug build (faster compilation):

```bash
wasm-pack build --target web --dev
```

## License

MIT OR Apache-2.0
