const mediaPath = /^\/files\/_media\/([a-f0-9]{32})$/;
const contentTypes = /^(?:audio\/(?:aac|flac|mp4|mpeg|ogg|wav)|video\/(?:mp4|quicktime|ogg|webm))$/;
const forwardedHeaders = new Set(['accept-ranges', 'content-length', 'content-range', 'etag']);
const replyTimeoutMs = 12_000;

globalThis.addEventListener('install', (event) => event.waitUntil(globalThis.skipWaiting()));
globalThis.addEventListener('activate', (event) => event.waitUntil(globalThis.clients.claim()));

globalThis.addEventListener('fetch', (event) => {
  const { request } = event;
  if (request.method !== 'GET' || (request.destination !== 'audio' && request.destination !== 'video')) return;
  const url = new globalThis.URL(request.url);
  const match = mediaPath.exec(url.pathname);
  if (url.origin === globalThis.location.origin && !url.search && match) {
    event.respondWith(mediaResponse(event, match[1]));
  }
});

function failure(status) {
  return new globalThis.Response(null, { status, headers: { 'Cache-Control': 'no-store' } });
}

function bodyFromPage(port) {
  let settle;
  let timer;
  function finish() {
    globalThis.clearTimeout(timer);
    settle?.();
    settle = undefined;
  }
  function cancel() {
    port.postMessage('cancel');
    port.close();
    finish();
  }

  return new globalThis.ReadableStream({
    start(controller) {
      function fail() {
        controller.error(new Error('Could not stream media from its page'));
        cancel();
      }
      port.onmessageerror = fail;
      port.onmessage = ({ data }) => {
        if (data instanceof globalThis.Uint8Array) controller.enqueue(data);
        else if (data === 'end') {
          controller.close();
          port.close();
        } else {
          fail();
          return;
        }
        finish();
      };
    },
    pull(controller) {
      return new Promise((resolve) => {
        settle = resolve;
        timer = globalThis.setTimeout(() => {
          controller.error(new Error('Timed out waiting for media from its page'));
          cancel();
        }, replyTimeoutMs);
        port.postMessage('pull');
      });
    },
    cancel
  });
}

function discardBody(reply) {
  if (reply?.body instanceof globalThis.ReadableStream) {
    void reply.body.cancel().catch(() => undefined);
  } else if (reply?.bodyPort instanceof globalThis.MessagePort) {
    reply.bodyPort.postMessage('cancel');
    reply.bodyPort.close();
  }
}

function makeResponse(reply) {
  const status = reply?.status;
  if (status !== 200 && status !== 206 && status !== 416) {
    return failure([401, 403, 404].includes(status) ? status : 503);
  }

  const headers = new globalThis.Headers({
    'Cache-Control': 'no-store',
    'X-Content-Type-Options': 'nosniff'
  });
  for (const [name, value] of reply.headers) {
    if (forwardedHeaders.has(name) && (status !== 416 || name === 'content-range')) headers.set(name, value);
  }
  if (status === 416) return new globalThis.Response(null, { status, headers });
  if (!contentTypes.test(reply.type)) {
    discardBody(reply);
    return failure(503);
  }
  const body = reply.body instanceof globalThis.ReadableStream ? reply.body
    : reply.bodyPort instanceof globalThis.MessagePort ? bodyFromPage(reply.bodyPort) : null;
  if (!body) return failure(503);
  headers.set('Content-Type', reply.type);
  return new globalThis.Response(body, { status, headers });
}

async function mediaResponse(event, key) {
  const client = event.clientId && await globalThis.clients.get(event.clientId);
  const { request } = event;
  if (!client || client.type !== 'window' || request.signal.aborted) return failure(404);

  return new Promise((resolve) => {
    const { port1, port2 } = new globalThis.MessageChannel();
    const finish = (response) => {
      globalThis.clearTimeout(timer);
      request.signal.removeEventListener('abort', cancel);
      port1.close();
      resolve(response);
    };
    const cancel = () => {
      port1.postMessage('cancel');
      finish(failure(503));
    };
    const timer = globalThis.setTimeout(cancel, replyTimeoutMs);
    request.signal.addEventListener('abort', cancel, { once: true });
    port1.onmessage = ({ data }) => {
      try {
        finish(makeResponse(data));
      } catch {
        discardBody(data);
        finish(failure(503));
      }
    };
    port1.onmessageerror = cancel;
    try {
      client.postMessage({
        type: 'arcdos-media',
        key,
        range: request.headers.get('Range'),
        ifRange: request.headers.get('If-Range')
      }, [port2]);
    } catch {
      port2.close();
      finish(failure(503));
    }
  });
}
