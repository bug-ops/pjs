/**
 * Minimal event emitter (internal). Replaces Node's `events`, so the browser
 * bundles need no polyfill; delivery order, `once` and the unhandled `error`
 * rule follow Node's `EventEmitter`.
 */

/** Maps each event name to the arguments its listeners receive. */
export type EventMap<T> = { [K in keyof T]: unknown[] };

/** A listener of one event; a returned promise is ignored. */
export type Listener<A extends unknown[]> = (...args: A) => unknown;

interface Registration<A extends unknown[]> {
  readonly listener: Listener<A>;
  readonly once: boolean;
}

type Registry<E extends EventMap<E>> = { [K in keyof E]?: Registration<E[K]>[] };

/** Typed event emitter, the base of `PJSClient` and `Transport`. */
export class Emitter<E extends EventMap<E>> {
  private registry: Registry<E> = {};

  /** Adds `listener` for `event`. */
  on<K extends keyof E>(event: K, listener: Listener<E[K]>): this {
    return this.add(event, { listener, once: false });
  }

  /** Adds `listener` for the next `event` only. */
  once<K extends keyof E>(event: K, listener: Listener<E[K]>): this {
    return this.add(event, { listener, once: true });
  }

  /** Removes the most recently added registration of `listener`. */
  off<K extends keyof E>(event: K, listener: Listener<E[K]>): this {
    const registrations = this.registry[event] ?? [];
    for (let i = registrations.length - 1; i >= 0; i--) {
      const registration = registrations[i];
      if (registration?.listener === listener) {
        this.drop(event, registration);
        break;
      }
    }
    return this;
  }

  /** Alias of {@link off}. */
  removeListener<K extends keyof E>(event: K, listener: Listener<E[K]>): this {
    return this.off(event, listener);
  }

  /** Removes every listener of `event`, or of all events without an argument. */
  removeAllListeners(event?: keyof E): this {
    if (event === undefined) {
      this.registry = {};
    } else {
      delete this.registry[event];
    }
    return this;
  }

  /** Number of listeners registered for `event`. */
  listenerCount(event: keyof E): number {
    return this.registry[event]?.length ?? 0;
  }

  /**
   * Calls the listeners of `event` in registration order; returns false when
   * there are none.
   *
   * @throws the first argument of an `error` event nobody listens to, and
   * whatever a listener throws (later listeners are then skipped).
   */
  emit<K extends keyof E>(event: K, ...args: E[K]): boolean {
    const calls = this.pendingCalls(event, args);
    if (calls.length === 0 && event === 'error') {
      const [error] = args;
      throw error instanceof Error ? error : new Error(`Unhandled error event: ${String(error)}`);
    }
    for (const call of calls) call();
    return calls.length > 0;
  }

  /** One call per current listener of `event`, for callers that isolate listener failures. */
  protected pendingCalls<K extends keyof E>(event: K, args: E[K]): Array<() => void> {
    return (this.registry[event] ?? []).map((registration) => () => {
      // A re-entrant emit may already have consumed a once() registration.
      if (registration.once && !this.drop(event, registration)) return;
      registration.listener.apply(this, args);
    });
  }

  private drop<K extends keyof E>(event: K, registration: Registration<E[K]>): boolean {
    const registrations = this.registry[event];
    if (!registrations?.includes(registration)) return false;
    this.registry[event] = registrations.filter((other) => other !== registration);
    return true;
  }

  private add<K extends keyof E>(event: K, registration: Registration<E[K]>): this {
    // Copy on write: an emit in progress keeps the list it started with.
    this.registry[event] = [...(this.registry[event] ?? []), registration];
    return this;
  }
}
