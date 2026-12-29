// The Wi-Fi setup page, served by Shoebill on the hotspot.
//
// The hotspot password is the 8-digit code on the device's screen, so joining
// the network is the gate; there is nothing to type here except Wi-Fi.
//
// Flow: pick network -> password -> (device leaves the hotspot to try it) ->
//   - success: device is on your Wi-Fi now. If your phone rejoins home Wi-Fi,
//     this page learns so from https://birds.shoes/api/setup/done.
//   - failure: the device brings the hotspot back with the SAME code. This page
//     says so if you are still on it (or reach the device again).

const $ = (id) => document.getElementById(id);
const show = (id) => document.querySelectorAll('.step').forEach((s) => s.classList.toggle('on', s.id === id));
const fail = (id, msg) => { const e = $(id); e.textContent = msg; e.hidden = !msg; if (msg) e.scrollIntoView({ block: 'center' }); };
const MAIN_DONE = 'https://birds.shoes/api/setup/done';

function fetchTimeout(url, opts = {}, ms = 4000) {
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), ms);
  return fetch(url, { cache: 'no-store', ...opts, signal: ctrl.signal }).finally(() => clearTimeout(timer));
}

async function api(path, opts = {}, ms = 15000) {
  const r = await fetchTimeout(path, { headers: { 'content-type': 'application/json' }, ...opts }, ms);
  let body = null;
  try { body = await r.json(); } catch { /* not JSON */ }
  if (!r.ok) throw new Error((body && body.error) || `Request failed (${r.status})`);
  return body;
}

async function readOutcome(url, ms) {
  try {
    const r = await fetchTimeout(url, {}, ms);
    if (!r.ok) return null;
    const d = await r.json();
    return d && typeof d.state === 'string' ? d : null;
  } catch {
    return null;
  }
}

// ---- pick the network ------------------------------------------------

let lockedTarget = null;

async function init() {
  const t = await readJson('/api/setup/target', 3500);
  if (t && typeof t.ssid === 'string' && t.ssid) {
    lockedTarget = { ssid: t.ssid, protected: t.protected !== false };
    $('back').style.display = 'none';
    $('b-retry').textContent = 'Enter password again';
    pick(lockedTarget);
    return;
  }
  loadNetworks();
}

async function readJson(url, ms) {
  try {
    const r = await fetchTimeout(url, {}, ms);
    if (!r.ok) return null;
    return await r.json();
  } catch {
    return null;
  }
}

async function loadNetworks() {
  if (lockedTarget) { pick(lockedTarget); return; }
  const ul = $('nets');
  ul.innerHTML = '<li><button disabled style="color:var(--muted)">Looking for networks…</button></li>';
  try {
    const nets = await api('/api/setup/scan');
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
    ul.innerHTML = '<li><button disabled style="color:var(--muted)">' + esc(e.message) + '</button></li>';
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
    await api('/api/setup/join', { method: 'POST', body: JSON.stringify({ ssid, password: pass }) }, 8000).catch(() => null);
  } finally {
    $('b-join').disabled = false;
  }
  await awaitOutcome();
};

async function awaitOutcome() {
  const started = Date.now();
  while (Date.now() - started < 150000) {
    const [local, main] = await Promise.all([
      readOutcome('/api/setup/done', 3000),
      readOutcome(MAIN_DONE, 4000),
    ]);
    // Reaching the device on the main site after it left the hotspot proves success.
    if ((main && main.state === 'joined') || (local && local.state === 'joined')) {
      show('s-ok');
      document.title = 'Connected';
      return;
    }
    const d = local || main;
    if (d) {
      if (d.state === 'joining' || d.state === 'hotspot') {
        $('wait-lead').textContent = d.state === 'joining' ? 'Connecting to your Wi-Fi…' : 'Still on the setup hotspot…';
      } else if (d.state === 'failed') {
        $('why').textContent = 'That network did not connect (check its password). The device is back on the "shoebill" hotspot with the SAME password on its screen.';
        show('s-retry');
        return;
      } else if (d.state === 'ended') {
        $('why').textContent = 'Wi-Fi setup ended on the device before joining a network. Start Wi-Fi Setup on the device to try again.';
        show('s-retry');
        return;
      }
    }
    await sleep(2000);
  }
  $('why').textContent = 'Could not confirm from this page. Check the device: if its screen says Connected, it is on your Wi-Fi and this page can be closed.';
  show('s-retry');
}
$('b-retry').onclick = () => {
  if (lockedTarget) { pick(lockedTarget); return; }
  show('s-net'); loadNetworks();
};

// ---- helpers -----------------------------------------------------------------

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const esc = (s) => String(s).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
function bars(sig) { const n = sig >= 70 ? 4 : sig >= 50 ? 3 : sig >= 30 ? 2 : 1; return '▁▃▅▇'.slice(0, n) + '<span style="opacity:.3">' + '▁▃▅▇'.slice(n) + '</span>'; }

init();
