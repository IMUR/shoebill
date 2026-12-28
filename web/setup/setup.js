// The Wi-Fi setup page. It runs on a phone that is joined to the device's
// hotspot, and must survive the device leaving that hotspot to join the
// admin's network: the radio is shared, so the link goes away for a moment.
//
// Flow: code -> pick network -> password -> (device leaves to try it) ->
// either the device is on the new network and this page says so, or the
// hotspot came back with a new code and the page starts over.

const $ = (id) => document.getElementById(id);
const show = (id) => document.querySelectorAll('.step').forEach((s) => s.classList.toggle('on', s.id === id));
const fail = (id, msg) => { const e = $(id); e.textContent = msg; e.hidden = !msg; if (msg) e.scrollIntoView({ block: 'center' }); };
let code = '';

async function api(path, opts = {}) {
  const r = await fetch(path, { headers: { 'content-type': 'application/json' }, ...opts });
  let body = null;
  try { body = await r.json(); } catch { /* not JSON */ }
  if (!r.ok) throw new Error((body && body.error) || `Request failed (${r.status})`);
  return body;
}

// ---- step 1: the code on the device's screen --------------------------------

$('code').addEventListener('input', (e) => { e.target.value = e.target.value.replace(/\D/g, ''); });
$('b-code').onclick = async () => {
  fail('e-code', '');
  const c = $('code').value.trim();
  if (c.length !== 8) return fail('e-code', 'Enter all eight digits.');
  $('b-code').disabled = true;
  try {
    code = c;
    await api('/api/setup/code', { method: 'POST', body: JSON.stringify({ code }) });
    show('s-net');
    await loadNetworks();
  } catch (e) {
    fail('e-code', e.message);
  } finally {
    $('b-code').disabled = false;
  }
};

// ---- step 2: pick the network ------------------------------------------------

async function loadNetworks() {
  const ul = $('nets');
  ul.textContent = '';
  ul.innerHTML = '<li><button disabled style="color:var(--muted)">Looking for networks…</button></li>';
  try {
    const nets = await api(`/api/setup/scan?code=${encodeURIComponent(code)}`);
    ul.textContent = '';
    if (!nets.length) { ul.innerHTML = '<li><button disabled style="color:var(--muted)">No networks found.</button></li>'; return; }
    for (const n of nets) {
      const li = document.createElement('li');
      const b = document.createElement('button');
      b.innerHTML = `<span>${esc(n.ssid)}${n.protected ? '' : '<span class="open">open</span>'}</span><span class="sig">${bars(n.signal)}</span>`;
      b.onclick = () => pick(n);
      li.appendChild(b);
      ul.appendChild(li);
    }
  } catch (e) {
    ul.innerHTML = '';
    fail('e-code', e.message);
  }
}
$('b-rescan').onclick = () => { show('s-net'); loadNetworks(); };

function pick(n) {
  $('ssid').textContent = n.ssid;
  $('pass').value = '';
  fail('e-pass', '');
  $('pass').placeholder = n.protected ? '' : 'This network is open';
  show('s-pass');
  $('s-pass').dataset.open = n.protected ? '' : '1';
  if (!n.protected) $('b-join').focus(); else $('pass').focus();
}
$('back').onclick = (e) => { e.preventDefault(); show('s-net'); };

// ---- step 3: password, then the device leaves --------------------------------

$('b-join').onclick = async () => {
  fail('e-pass', '');
  const ssid = $('ssid').textContent;
  const pass = $('pass').value;
  if (!$('s-pass').dataset.open && pass.length < 8) return fail('e-pass', 'A Wi-Fi password has at least 8 characters.');
  $('b-join').disabled = true;
  show('s-wait');
  try {
    // The device answers first, then drops the hotspot. If this fetch throws
    // because the link vanished mid-request, that is expected; keep going.
    await api('/api/setup/join', { method: 'POST', body: JSON.stringify({ code, ssid, password: pass }) }).catch(() => null);
  } finally {
    $('b-join').disabled = false;
  }
  await awaitOutcome();
};

// The link is gone. Poll until the device answers again: on the new network
// (success) or on the hotspot (failure — it came back with a fresh code).
async function awaitOutcome() {
  const started = Date.now();
  let offline = 0;
  while (Date.now() - started < 120000) {
    try {
      const r = await fetch('/api/setup/done', { cache: 'no-store' });
      if (r.ok) {
        const d = await r.json();
        if (d.joined) { show('s-ok'); document.title = 'Connected'; return; }
        if (d.retry) { $('why').textContent = d.detail || $('why').textContent; code = ''; $('code').value = ''; show('s-retry'); return; }
      }
      offline = 0;
    } catch {
      offline++;
    }
    await sleep(offline > 3 ? 2500 : 1000);
  }
  $('why').textContent = 'The device did not answer in time. It may have joined the network without confirming; check its screen.';
  show('s-retry');
}
$('b-retry').onclick = () => { show('s-code'); $('code').focus(); };

// ---- helpers -----------------------------------------------------------------

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const esc = (s) => String(s).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
function bars(sig) { const n = sig >= 70 ? 4 : sig >= 50 ? 3 : sig >= 30 ? 2 : 1; return '▁▃▅▇'.slice(0, n) + '<span style="opacity:.3">' + '▁▃▅▇'.slice(n) + '</span>'; }
