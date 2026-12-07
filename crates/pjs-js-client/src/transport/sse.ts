/**
 * Server-Sent Events Transport - the HTTP transport reading
 * `GET .../frames/stream` as `text/event-stream`.
 *
 * The response is read with `fetch`, so headers and the abort signal apply to
 * it as to every other request, and no `EventSource` is needed. The server
 * sends one frame per event and ends the body after the last one; there is no
 * automatic reconnection.
 */

import { FrameLedger, HttpTransport, LineHandler } from './http.js';
import { field } from './json-record.js';
import { SHUTDOWN_EVENT } from './base.js';
import { PJSError, PJSErrorType } from '../types/index.js';

/** Splits an event-stream line into field name and value; a comment has an empty name. */
function parseField(line: string): [name: string, value: string] {
  const colon = line.indexOf(':');
  if (colon === -1) return [line, ''];
  const valueStart = line.startsWith(' ', colon + 1) ? colon + 2 : colon + 1;
  return [line.slice(0, colon), line.slice(valueStart)];
}

/**
 * Server-Sent Events transport implementation.
 *
 * Requires `globalThis.fetch` (browsers, Node 22+). Lines may end in LF or CRLF.
 *
 * @experimental The transport surface may change before it is declared stable.
 */
export class SSETransport extends HttpTransport {
  protected override readonly accept: string = 'text/event-stream';

  protected override createLineHandler(ledger: FrameLedger): LineHandler {
    let event = '';
    let data: string[] = [];

    const dispatch = (): boolean => {
      const name = event;
      const text = data.join('\n');
      const empty = data.length === 0;
      event = '';
      data = [];
      return !empty && this.handleEvent(name, text, ledger);
    };

    return {
      line: (raw) => {
        const line = raw.endsWith('\r') ? raw.slice(0, -1) : raw;
        if (line === '') return dispatch();
        const [name, value] = parseField(line);
        if (name === 'event') event = value;
        else if (name === 'data') data.push(value);
        return false;
      },
      // An event without its closing blank line is incomplete and is discarded.
      end: () => false
    };
  }

  /** Handles one dispatched event; returns true when the stream is over. */
  private handleEvent(name: string, data: string, ledger: FrameLedger): boolean {
    switch (name) {
      case '':
      case 'message':
      case 'frame':
        this.acceptFrame(ledger, this.parseFrame(data));
        return ledger.completed;
      case SHUTDOWN_EVENT:
        this.emitShutdown();
        return true;
      case 'error':
        this.emitServerError(data);
        return false;
      default:
        return false;
    }
  }

  private emitServerError(data: string): void {
    let details: unknown;
    try {
      details = JSON.parse(data);
    } catch {
      details = { data };
    }
    const message = field(details, 'message');
    this.emitError(new PJSError(
      PJSErrorType.ProtocolError,
      typeof message === 'string' ? message : 'Server error',
      details
    ));
  }
}
