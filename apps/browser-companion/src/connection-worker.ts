import { SocketTransport } from './socket-transport.ts';
import { attachConnectionPort } from './worker-session.ts';

const worker = globalThis as typeof globalThis & { onconnect: (event: MessageEvent) => void };
worker.onconnect = event => attachConnectionPort(event.ports[0], () => new SocketTransport());
