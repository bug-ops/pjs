import { describe, expect, test } from '@jest/globals';
import { Emitter } from '../../src/core/emitter.js';

type Events = { value: [value: number]; error: [error: Error] };

describe('Emitter', () => {
  test('delivers in registration order and reports whether anyone listened', () => {
    const emitter = new Emitter<Events>();
    const seen: string[] = [];
    expect(emitter.emit('value', 0)).toBe(false);

    emitter.on('value', (value) => seen.push(`a${value}`)).on('value', (value) => seen.push(`b${value}`));

    expect(emitter.emit('value', 1)).toBe(true);
    expect(seen).toEqual(['a1', 'b1']);
  });

  test('once() fires a single time, also when its listener emits again', () => {
    const emitter = new Emitter<Events>();
    let calls = 0;
    emitter.once('value', () => {
      calls += 1;
      emitter.emit('value', 2);
    });

    emitter.emit('value', 1);

    expect(calls).toBe(1);
    expect(emitter.listenerCount('value')).toBe(0);
  });

  test('off() removes one registration, removeAllListeners() the rest', () => {
    const emitter = new Emitter<Events>();
    const listener = (): void => {};
    emitter.on('value', listener).on('value', listener).once('value', listener);

    emitter.off('value', listener);
    expect(emitter.listenerCount('value')).toBe(2);

    emitter.removeAllListeners();
    expect(emitter.listenerCount('value')).toBe(0);
  });

  test('an error nobody listens to is thrown', () => {
    const error = new Error('boom');

    expect(() => new Emitter<Events>().emit('error', error)).toThrow(error);
  });
});
