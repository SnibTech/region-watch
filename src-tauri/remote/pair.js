// What a browser that is not paired gets. The code comes after the "#" of the address the
// computer shows, so it is never part of a request's address: it is taken out of the address
// bar at once and handed in with one POST. The computer answers with a cookie that scripts
// cannot read, and from then on this address shows the real page.
const $ = (sel) => document.querySelector(sel);
const say = (text) => { $('#pair-say').textContent = text; };
// the code out of what was scanned or pasted: 32 hex digits, alone or after "pair="
const codeIn = (text) => (/(?:^|pair=)([0-9a-f]{32})$/i.exec(String(text).trim()) || [])[1] || '';

async function pair(code) {
  $('#pair-go').disabled = true;
  say('Pairing this browser…');
  try {
    const r = await fetch('api/pair', { method: 'POST', cache: 'no-store', headers: { 'Content-Type': 'application/json', 'X-Region-Watch': '1' }, body: JSON.stringify({ code }) });
    if (r.ok) return location.replace(location.pathname + location.search);
    say(r.status === 429 ? 'Too many tries. Wait a minute, then press Pair a device in Settings on the computer for a new code.'
      : r.status === 403 && (await r.clone().text()).startsWith('Only') ? 'Only the owner of the computer can open this page.'
      : 'This code was used already or is too old. On the computer, open Settings and press Pair a device for a new one.');
  } catch (_) {
    say('The computer did not answer. Check that it is on and that this device is signed in to Tailscale, then try again.');
  }
  $('#pair-go').disabled = false;
}

$('#pair-form').addEventListener('submit', (e) => {
  e.preventDefault();
  const code = codeIn($('#pair-code').value);
  $('#pair-code').value = '';
  if (code) pair(code); else say('That is not a pairing address. On the computer, open Settings, press Pair a device and copy the address shown there.');
});

const fromAddress = codeIn(location.hash.slice(1));
if (location.hash) history.replaceState(null, '', location.pathname + location.search);
if (fromAddress) pair(fromAddress);
