/**
 * Regression test for #879: `PJSClient.stream()` drives the WASM transport,
 * which used to read only a `jsonData` option the client never passes.
 */

import { expect, test } from '@jest/globals';
import { PJSClient } from '../../src/core/client.js';
import { Priority, TransportType } from '../../src/types/index.js';
import { describeWasmPkg } from './wasm-pkg.js';

describeWasmPkg('PJSClient over the WASM transport', () => {
  test('streams options.data, also for a second stream on the same client', async () => {
    const client = new PJSClient({ baseUrl: 'wasm://local', transport: TransportType.WASM });
    const first = { id: 1, name: 'Ada', tags: ['a', 'b'], nested: { active: true } };
    const second = [1, 2, 3];

    expect(await client.stream('/', { data: first })).toEqual(first);
    expect(await client.stream('/', { data: second })).toEqual(second);

    await client.disconnect();
  });

  test('withholds fields below priorityThreshold', async () => {
    const client = new PJSClient({
      baseUrl: 'wasm://local',
      transport: TransportType.WASM,
      priorityThreshold: Priority.High
    });
    const data = { id: 1, name: 'Ada', reviews: ['long', 'tail'] };

    const result = await client.stream<Partial<typeof data>>('/', { data });

    expect(result).toMatchObject({ id: 1, name: 'Ada' });
    expect(result.reviews).not.toEqual(data.reviews);

    await client.disconnect();
  });

  test('disconnect() from a frame callback rejects the stream and resolves (#1023)', async () => {
    const client = new PJSClient({ baseUrl: 'wasm://local', transport: TransportType.WASM });
    const rendered: unknown[] = [];
    let closed: Promise<void> | undefined;

    const streamed = client.stream('/', {
      data: { id: 1, name: 'Ada', reviews: ['a', 'b'] },
      onRender: (data) => {
        rendered.push(data);
        closed = client.disconnect();
      }
    });

    await expect(streamed).rejects.toMatchObject({ message: 'Client disconnected' });
    await expect(closed).resolves.toBeUndefined();
    expect(rendered).toHaveLength(1);
  });

  test('a stream started from a frame callback runs after the current one', async () => {
    const client = new PJSClient({ baseUrl: 'wasm://local', transport: TransportType.WASM });
    const first = { id: 1, name: 'Ada', reviews: ['a'] };
    const second = { id: 2, name: 'Grace' };
    let nested: Promise<unknown> | undefined;

    const outer = await client.stream('/', {
      data: first,
      onRender: () => {
        nested ??= client.stream('/', { data: second });
      }
    });

    expect(outer).toEqual(first);
    expect(await nested).toEqual(second);

    await client.disconnect();
  });
});
