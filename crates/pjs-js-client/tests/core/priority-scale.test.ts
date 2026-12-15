import { describe, expect, it } from '@jest/globals';
import { Priority } from '../../src/types/index.js';

describe('Priority scale', () => {
  // Mirrors pjson-rs-domain `Priority` constants and the WASM `PriorityConstants` (#913).
  it('matches the Rust and WASM priority constants', () => {
    expect({
      Critical: Priority.Critical,
      High: Priority.High,
      Medium: Priority.Medium,
      Low: Priority.Low,
      Background: Priority.Background
    }).toEqual({ Critical: 100, High: 80, Medium: 50, Low: 25, Background: 10 });
  });
});
