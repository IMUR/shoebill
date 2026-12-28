<!--
  The sign-in page. It replaces the whole shell when the device says this
  browser must sign in: no menu, no header, nothing else to reach. One name,
  one passphrase, one button. A wrong answer is said plainly; too many wrong
  answers and the button waits, as the device insists.
-->
<script lang="ts">
  import { errorText } from '../lib/api';
  import { app, signIn } from '../lib/state.svelte';

  let user = $state('');
  let password = $state('');
  let busy = $state(false);
  let problem = $state('');
  let waitUntil = $state(0);
  let now = $state(Date.now());

  const site = $derived(app.status?.site ?? '');
  let secondsLeft = $derived(Math.max(0, Math.ceil((waitUntil - now) / 1000)));

  $effect(() => {
    if (waitUntil === 0) return;
    const t = setInterval(() => {
      now = Date.now();
      if (now >= waitUntil) {
        waitUntil = 0;
        clearInterval(t);
      }
    }, 250);
    return () => clearInterval(t);
  });

  async function submit(e?: SubmitEvent) {
    e?.preventDefault();
    if (busy || secondsLeft > 0) return;
    busy = true;
    problem = '';
    const answer = await signIn(user, password);
    busy = false;
    if (answer === null) return; // signed in: the shell takes over
    password = '';
    const wait = /^Too many tries\. Wait (\d+) s\.$/.exec(answer);
    if (wait) waitUntil = Date.now() + Number(wait[1]) * 1000;
    problem = wait ? `Too many tries. Try again in ${wait[1]} s.` : answer;
  }
</script>

<main class="signin">
  <form onsubmit={submit} aria-labelledby="signin-title">
    {#if site}<div class="brand mono">{site}</div>{/if}
    <h1 id="signin-title">Welcome</h1>
    <p class="muted">Sign in to see your birds.</p>

    <label>
      Name
      <input type="text" name="username" autocomplete="username" bind:value={user} autocapitalize="off" spellcheck="false" disabled={busy} />
    </label>
    <label>
      Passphrase
      <input type="password" name="password" autocomplete="current-password" bind:value={password} disabled={busy} />
    </label>

    {#if problem}<p class="problem" role="alert">{problem}</p>{/if}

    <button class="btn primary" type="submit" onclick={(e) => { e.preventDefault(); submit(); }} disabled={busy || secondsLeft > 0 || !user.trim() || !password}>
      {busy ? 'Signing in…' : secondsLeft > 0 ? `Wait ${secondsLeft} s` : 'Sign in'}
    </button>
    {#if app.offline}<p class="problem" role="alert">{errorText(app.offline)}</p>{/if}
  </form>
</main>

<style>
  .signin { min-height: 100dvh; display: grid; place-items: center; padding: 24px; background: var(--bg); }
  form { width: 100%; max-width: 360px; display: flex; flex-direction: column; gap: 14px; }
  .brand { color: var(--muted); font-size: 12px; letter-spacing: 0.06em; text-transform: uppercase; text-align: center; }
  h1 { margin: 0; font-size: 28px; font-weight: 600; text-align: center; }
  p { margin: 0; text-align: center; }
  label { display: flex; flex-direction: column; gap: 6px; font-size: 14px; color: var(--soft); }
  input { min-height: 48px; border-radius: 12px; border: 1px solid var(--edge); background: var(--card); color: var(--text); padding: 0 14px; font-size: 17px; }
  input:focus { outline: 2px solid var(--amber); outline-offset: 1px; }
  .btn { min-height: 48px; margin-top: 4px; }
  .problem { color: var(--red); font-size: 14px; }
</style>
