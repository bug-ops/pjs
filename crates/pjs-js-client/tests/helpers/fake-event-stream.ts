/**
 * Scripted `text/event-stream` bodies for the SSE transport tests. It wraps the
 * installed `fetch`: every `GET .../frames/stream` answers with a body the test
 * writes to, all other requests pass through.
 */

export const flush = async (): Promise<void> => {
  for (let i = 0; i < 3; i++) await new Promise((resolve) => setTimeout(resolve, 0));
};

/** The event the server sends for one frame. */
export const frameEvent = (frame: unknown): string => `data: ${JSON.stringify(frame)}\n\n`;

type Chunk = ReadableStreamReadResult<Uint8Array>;

export class FakeEventStream {
  /** True once the transport cancelled the body or aborted the request. */
  closed = false;
  private readonly chunks: Chunk[] = [];
  private failure?: Error;
  private wake?: () => void;

  constructor(readonly url: string, signal: AbortSignal | null | undefined) {
    signal?.addEventListener('abort', () => {
      this.closed = true;
      this.fail(new DOMException('aborted', 'AbortError'));
    });
  }

  write(text: string): void {
    this.push({ done: false, value: new TextEncoder().encode(text) });
  }

  deliver(frame: unknown): void {
    this.write(frameEvent(frame));
  }

  named(event: string, data: string): void {
    this.write(`event: ${event}\ndata: ${data}\n\n`);
  }

  end(): void {
    this.push({ done: true, value: undefined });
  }

  fail(error: Error = new TypeError('network error')): void {
    this.failure = error;
    this.wake?.();
  }

  response(): Response {
    const reader = {
      read: () => this.read(),
      cancel: () => {
        this.closed = true;
        return Promise.resolve();
      },
      releaseLock: () => {}
    };
    return { ok: true, status: 200, statusText: 'OK', body: { getReader: () => reader } } as unknown as Response;
  }

  private push(chunk: Chunk): void {
    this.chunks.push(chunk);
    this.wake?.();
  }

  private async read(): Promise<Chunk> {
    for (;;) {
      if (this.failure) throw this.failure;
      const chunk = this.chunks.shift();
      if (chunk) return chunk;
      await new Promise<void>((resolve) => {
        this.wake = resolve;
      });
    }
  }
}

export interface FakeEventStreams {
  /** One entry per frame read, oldest first. */
  readonly streams: FakeEventStream[];
  restore(): void;
}

export function installFakeEventStreams(): FakeEventStreams {
  const next = globalThis.fetch;
  const streams: FakeEventStream[] = [];
  globalThis.fetch = (input: RequestInfo | URL, init?: RequestInit): Promise<Response> => {
    const url = String(input instanceof URL ? input.href : input);
    if (!new URL(url).pathname.endsWith('/frames/stream')) return next(input, init);
    const stream = new FakeEventStream(url, init?.signal);
    streams.push(stream);
    return Promise.resolve(stream.response());
  };
  return {
    streams,
    restore: () => {
      globalThis.fetch = next;
    }
  };
}
