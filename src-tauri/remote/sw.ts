// Shows the notifications the computer sends, also while the page is closed.
const worker = ((): ServiceWorkerGlobalScope => {
  if (!(self instanceof ServiceWorkerGlobalScope)) throw new Error('This script is a service worker.');
  return self;
})();

// A text of what the computer sent, if it is there.
function text(of: unknown, key: string): string | undefined {
  if (typeof of !== 'object' || of === null) return undefined;
  const value: unknown = Reflect.get(of, key);
  return typeof value === 'string' ? value : undefined;
}

worker.addEventListener('install', () => { void worker.skipWaiting(); });
worker.addEventListener('activate', (e) => { e.waitUntil(worker.clients.claim()); });

worker.addEventListener('push', (e) => {
  let d: unknown;
  try { d = e.data?.json(); } catch { /* a message with no text still gets shown */ }
  const url = new URL(text(d, 'url') || './', worker.registration.scope).href;
  e.waitUntil(worker.registration.showNotification(text(d, 'title') || 'Region Watch', { body: text(d, 'body') || '', icon: 'icon.png', badge: 'icon.png', tag: url, data: { url } }));
});

worker.addEventListener('notificationclick', (e) => {
  e.notification.close();
  const url = text(e.notification.data, 'url') || worker.registration.scope;
  e.waitUntil(worker.clients.matchAll({ type: 'window', includeUncontrolled: true }).then((list) => {
    const mine = list.find((c) => c.url.startsWith(worker.registration.scope));
    return mine ? mine.navigate(url).then((c) => (c ?? mine).focus()) : worker.clients.openWindow(url);
  }));
});
