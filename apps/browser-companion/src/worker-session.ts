import { BackgroundConnection, type ConnectionTransport } from './background-connection.ts';

type Frame = Record<string, unknown>;
type WorkerMessage =
  | { type: 'connect' | 'close' }
  | { type: 'page-activity'; sentAt: number }
  | { type: 'feedback-ack'; id: number }
  | { type: 'request' | 'subscribe-feedback'; id: number; frame: Frame };

interface WorkerSocket extends ConnectionTransport {
  onfeedback?: (reply: Frame) => void;
}

type Timer = ReturnType<typeof setTimeout>;
interface WorkerClock {
  performance: Pick<Performance, 'now' | 'timeOrigin'>;
  setTimeout(callback: () => void, delay: number): Timer;
  clearTimeout(timer: Timer | undefined): void;
}

/** One port owns its primary connection, replaceable feedback stream and timers. */
export function attachConnectionPort(
  port: MessagePort,
  createSocket: () => WorkerSocket,
  clock: WorkerClock = globalThis,
): void {
  const socket = createSocket();
  const now = () => clock.performance.now();
  let visuals: WorkerSocket | undefined;
  let closed = false, connected = false, connecting = false, maintaining = false;
  let timer: Timer | undefined, retry: Timer | undefined;
  let deadline: number | undefined;

  function send(message: Frame) {
    if (!closed) port.postMessage(message);
  }

  // The page can be stalled while the worker keeps receiving feedback. Use
  // the shared monotonic time base for both pushed events and explicit resyncs.
  function sendReply(type: 'feedback' | 'result', id: number, reply: Frame) {
    const timing = reply.feedback ? { sentAt: clock.performance.timeOrigin + now() } : {};
    send({ type, id, reply, ...timing });
  }

  function sendError(id: number, error: unknown) {
    send({ type: 'result', id, error: String(error instanceof Error ? error.message : error) });
  }

  const connection = new BackgroundConnection(socket, now, (reply, id) => sendReply('feedback', id, reply));

  function stop() {
    if (closed) return;
    send({ type: 'closed' });
    closed = true;
    clock.clearTimeout(timer);
    clock.clearTimeout(retry);
    visuals?.close();
    connection.close();
    port.close();
  }

  function schedule() {
    if (closed || !connected || maintaining) return;
    const next = connection.nextMaintenanceAt();
    if (next === deadline) return;
    clock.clearTimeout(timer);
    timer = undefined;
    deadline = next;
    if (next !== undefined) timer = clock.setTimeout(maintain, Math.max(0, Math.ceil(next - now())));
  }

  async function maintain() {
    timer = undefined;
    deadline = undefined;
    maintaining = true;
    try {
      await connection.tick();
    } catch {
      stop();
    } finally {
      maintaining = false;
      schedule();
    }
  }

  socket.onclose = () => { if (connected) stop(); };
  async function connect() {
    if (closed || connected || connecting || retry !== undefined) return;
    connecting = true;
    try {
      await connection.connect();
      if (closed) return;
      connected = true;
      schedule();
      send({ type: 'connected' });
    } catch {
      if (!closed) {
        retry = clock.setTimeout(() => {
          retry = undefined;
          void connect();
        }, 1000);
      }
    } finally {
      connecting = false;
    }
  }

  async function subscribe(id: number, frame: Frame) {
    try {
      const previous = visuals;
      const stream = createSocket();
      visuals = stream;
      previous?.close();
      stream.onfeedback = reply => {
        if (visuals !== stream) return;
        if (reply.type === 'assignments-event') send({ type: 'assignments', reply });
        else connection.deliverFeedback(reply);
      };
      stream.onclose = () => {
        if (visuals !== stream) return;
        visuals = undefined;
        send({ type: 'feedback-closed' });
      };
      await stream.connect();
      send({ type: 'result', id, reply: await stream.request(frame) });
    } catch (error) {
      sendError(id, error);
      stop();
    }
  }

  port.onmessage = async ({ data }: MessageEvent<WorkerMessage>) => {
    switch (data.type) {
      case 'close':
        stop();
        break;
      case 'connect':
        await connect();
        break;
      case 'page-activity': {
        const received = now();
        const at = data.sentAt - clock.performance.timeOrigin;
        if (Number.isFinite(at)) connection.notePageActivity(Math.min(at, received));
        schedule();
        send({ type: 'page-activity-ack' });
        break;
      }
      case 'feedback-ack':
        try {
          await connection.acknowledgeFeedback(data.id);
        } catch {
          stop();
        }
        break;
      case 'subscribe-feedback':
        await subscribe(data.id, data.frame);
        break;
      case 'request':
        try {
          sendReply('result', data.id, await connection.request(data.frame));
        } catch (error) {
          sendError(data.id, error);
        } finally {
          schedule();
        }
        break;
    }
  };
  port.start();
}
