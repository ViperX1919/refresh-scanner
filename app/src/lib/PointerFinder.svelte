<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type Choice, type ListRow, type PointerJob, type PointerRunning } from './api';
  import Icon from './Icon.svelte';
  import PointerPick from './PointerPick.svelte';
  import { attempt } from './toast.svelte';

  let {
    entry,
    job,
    running,
    alive,
    onsearch,
    onchanged,
    onshow,
    onadded,
    onclose,
  }: {
    entry: ListRow;
    /** The search saved for this entry, if any. */
    job: PointerJob | undefined;
    /** The search running now, which may be for another entry. */
    running: PointerRunning | null;
    alive: boolean;
    onsearch: () => void;
    onchanged: () => Promise<void>;
    /** Closes, with this entry selected in the saved list. */
    onshow: () => void;
    /** Closes, with these newly added entries selected. */
    onadded: (ids: number[]) => Promise<void>;
    onclose: () => void;
  } = $props();

  const mine = $derived(running?.id === entry.id ? running : null);
  /** For a value named like a coordinate, the one that sits beside it. */
  const partner = $derived.by(() => {
    const words = entry.name.split(' ');
    if (words.some((w) => w === 'Y' || w === 'y')) return { name: 'X', direction: -1 as const };
    if (words.some((w) => w === 'X' || w === 'x')) return { name: 'Y', direction: 1 as const };
    return null;
  });

  async function addPartner() {
    if (!partner) return;
    const { direction } = partner;
    await attempt(async () => onadded([await api.listAddNeighbour(entry.id, direction)]));
  }

  let choices = $state<Choice[]>([]);
  /** The first check since the dialog opened has come back. */
  let checked = $state(false);
  /** Addresses whose value changed in the last couple of seconds. */
  let moving = $state<string[]>([]);
  let typed = $state('');
  let busy = $state(false);
  /** Showing the pointers themselves instead of the values. */
  let picking = $state(false);

  const seen = new Map<string, { value: string; changed: number }>();

  /** A decimal number no game would hold: the pointer has landed on something else. */
  function junk(value: string) {
    if (entry.valueType !== 'f32' && entry.valueType !== 'f64') return false;
    const n = Math.abs(Number(value));
    return !Number.isFinite(n) || n > 1e9 || (n !== 0 && n < 1e-6);
  }

  async function check() {
    const found = await api.pointerCheck(entry.id);
    const now = Date.now();
    for (const choice of found) {
      const last = seen.get(choice.address);
      const changed = last && last.value !== choice.value ? now : (last?.changed ?? 0);
      seen.set(choice.address, { value: choice.value, changed });
    }
    moving = found.filter((c) => now - seen.get(c.address)!.changed < 2000).map((c) => c.address);
    // Anything that has moved comes first and stays there, junk goes last, and
    // the rest keep the order sent: most agreed on first.
    const place = (c: Choice) => (junk(c.value) ? 2 : seen.get(c.address)!.changed ? 0 : 1);
    choices = found.sort((a, b) => place(a) - place(b));
    checked = true;
  }

  onMount(() => {
    let stopped = false;
    let timer: ReturnType<typeof setTimeout>;
    // Keeps the choices live. A slow check on a big search is repeated less often.
    async function loop() {
      let wait = 600;
      if (job && alive && !mine && !busy && !picking) {
        const started = performance.now();
        try {
          await check();
          wait = Math.max(wait, (performance.now() - started) * 5);
        } catch (error) {
          console.error(error);
        }
      }
      if (!stopped) timer = setTimeout(loop, wait);
    }
    loop();
    return () => {
      stopped = true;
      clearTimeout(timer);
    };
  });

  // A closed or restarted game makes what was shown meaningless.
  $effect(() => {
    if (!alive || mine) {
      choices = [];
      checked = false;
      seen.clear();
    }
  });

  async function act(action: () => Promise<unknown>) {
    busy = true;
    await attempt(action);
    await attempt(onchanged);
    if (job && alive) await attempt(check);
    busy = false;
  }

  const confirm = (address: string) => act(() => api.pointerConfirm(entry.id, address));

  async function confirmTyped() {
    await confirm(typed);
    typed = '';
  }

  /**
   * Until the game changes, nearly every pointer leads to the same place, and
   * agreeing with that would rule out next to nothing.
   */
  const idle = (choice: Choice) => !!job && !job.newRun && choice.pointers >= job.candidates * 0.95;

  /** Nothing to choose between: the next move is in the game, not here. */
  const waiting = $derived(!!job && !job.newRun && choices.every(idle));

  const strength = $derived.by(() => {
    if (!job) return '';
    if (job.restarts >= 2) return `Solid: survived ${job.restarts} restarts`;
    if (job.restarts === 1) return 'Good: survived a restart';
    if (job.checks) return 'Fair: checked, but not through a restart yet';
    return 'Not proven yet';
  });

  const next = $derived.by(() => {
    if (!job) return '';
    if (!alive) return 'Start the game again. Refresh reconnects by itself.';
    if (job.restarts >= 2) {
      return `Done. ${entry.name} uses this pointer from now on. No more restarts needed.`;
    }
    if (job.newRun) return 'Get back into the game, move, and press This is it on the value that follows you.';
    if (checked && !waiting) return 'Move in the game and press This is it on the value that follows you.';
    if (job.restarts === 1) return 'To be sure, close the game and open it once more. Then come back here.';
    return 'Close the game and open it again. Then come back here.';
  });

  function keys(event: KeyboardEvent) {
    if (event.key !== 'Escape') return;
    if (picking) picking = false;
    else onclose();
  }
</script>

<svelte:window onkeydown={keys} />

<div class="backdrop" role="presentation" onclick={(e) => e.target === e.currentTarget && onclose()}>
  <div class="panel dialog" role="dialog" aria-label="Pointer finder">
    <div class="panel-head">
      <h2>Pointer for {entry.name || 'unnamed'}</h2>
      <span class="spacer"></span>
      <button class="ghost" onclick={onclose} aria-label="Close"><Icon name="close" /></button>
    </div>

    {#if mine}
      <p class="next">{mine.phase || 'Starting'}…</p>
      <progress aria-label="Search progress" max="1" value={mine.fraction}></progress>
      <p class="dim">You can close this and keep playing: the search carries on.</p>
      <div class="foot">
        <span class="spacer"></span>
        <button onclick={() => attempt(api.pointerCancel)}>Cancel search</button>
      </div>
    {:else if !job}
      <p class="next">No pointer yet for this address.</p>
      <p class="dim">
        {entry.address ? `It is at ${entry.address} now.` : 'The address no longer works: find the value with a scan and save it again.'}
      </p>
      {#if running}<p class="dim">Another search is running. Wait for it to finish.</p>{/if}
      <div class="foot">
        <span class="spacer"></span>
        <button class="primary" disabled={!alive || !entry.address || !!running} onclick={onsearch}>Search for a pointer</button>
      </div>
    {:else if picking}
      <div class="state">
        <span class="strength" class:good={job.restarts > 0}>Pick a pointer</span>
        <span class="dim">{strength}</span>
        <span class="spacer"></span>
        <button onclick={() => (picking = false)}><Icon name="left" />Back</button>
      </div>
      <PointerPick id={entry.id} {alive} {onadded} />
    {:else}
      <div class="state">
        <span class="strength" class:good={job.restarts > 0}>{strength}</span>
        <span class="dim">{job.candidates.toLocaleString()} possible {job.candidates === 1 ? 'pointer' : 'pointers'} left</span>
      </div>
      <p class="next" role="status">{next}</p>
      {#if job.restarts >= 2 && job.candidates > 1}
        <p class="dim">The ones left all reach the value, so more restarts will not remove many. Any near the top is good.</p>
      {:else if alive && job.candidates > 20}
        <p class="dim">
          You don't check these one by one: each restart rules out most of them at once.
        </p>
      {/if}

      <div class="listed">
        <div>
          {#if job.checks}
            <strong>Already in your saved list.</strong> {entry.name} uses this pointer:
          {:else}
            {entry.name} stays in your saved list, and switches to a pointer after your first check. Best guess:
          {/if}
          <p class="best">
            <span class="mono static" title={job.best}>{job.best}</span>
            {#if job.checks && job.backups}<span class="dim">+ {job.backups} {job.backups === 1 ? 'backup' : 'backups'}</span>{/if}
          </p>
        </div>
        <button onclick={onshow}>Show in list</button>
        {#if partner && job.checks}
          <button
            disabled={!alive}
            title="Uses this pointer, {partner.direction < 0 ? 'one value earlier' : 'one value later'}. Walk about to check it."
            onclick={addPartner}
          >
            <Icon name="plus" />Add {partner.name} too
          </button>
        {/if}
        <button class:primary={job.restarts >= 2} disabled={!alive} onclick={() => (picking = true)}>
          <Icon name="pointer" />Pick a pointer
        </button>
      </div>

      <div class="table-wrap">
        <table>
          <thead>
            <tr>
              <th>Value now</th>
              <th>Address</th>
              <th title="How many of the possible pointers lead here">Pointers</th>
              <th class="pick"></th>
            </tr>
          </thead>
          <tbody>
            {#each choices as choice (choice.address)}
              <tr class:moving={moving.includes(choice.address)}>
                <td class="mono value">{choice.value}</td>
                <td class="mono dim">{choice.address}</td>
                <td>{choice.pointers.toLocaleString()}</td>
                <td class="pick">
                  {#if idle(choice)}
                    <span class="dim">{job.restarts ? 'confirmed' : 'restart first'}</span>
                  {:else}
                    <button class:primary={moving.includes(choice.address)} disabled={busy} onclick={() => confirm(choice.address)}>This is it</button>
                  {/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
        {#if !choices.length}
          <div class="empty">
            {#if !alive}
              Waiting for the game.
            {:else if checked}
              None of the pointers lead anywhere right now. Get to where the value exists (join a match, for example).
            {:else}
              Checking…
            {/if}
          </div>
        {/if}
      </div>

      <form onsubmit={(e) => { e.preventDefault(); confirmTyped(); }}>
        <span class="dim">Not listed? Scan for the value, right-click it and choose This is {entry.name}, or type its address:</span>
        <input class="mono" aria-label="The value's address" placeholder="Address" bind:value={typed} />
        <button type="submit" disabled={!alive || busy || !typed.trim()}>Check it</button>
      </form>

      <div class="foot">
        <button disabled={!job.checks || !alive || busy} onclick={() => act(() => api.pointerUndo(entry.id))}>Undo last check</button>
        <button disabled={!alive || !entry.address || !!running || busy} title="Start over from where the value is now" onclick={onsearch}>
          Search again
        </button>
        <span class="spacer"></span>
        <button onclick={onclose}>Close</button>
      </div>
    {/if}
  </div>
</div>

<style>
  .dialog { width: min(700px, 96vw); max-height: min(620px, 92vh); padding: 12px 16px 16px; }
  p { margin: 0; padding-bottom: 10px; max-width: 70ch; }
  .next { font-size: 17px; }
  progress { width: 100%; height: 8px; margin-bottom: 10px; accent-color: var(--course); }
  .state { display: flex; flex-wrap: wrap; align-items: baseline; gap: 12px; padding-bottom: 6px; }
  .strength { font-size: 20px; font-weight: 700; }
  .strength.good { color: var(--good); }
  .listed { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; margin-bottom: 10px; padding: 8px 10px; border: 1px solid var(--line); background: var(--panel); }
  .listed > div { flex: 1 1 100%; min-width: 0; }
  .best { display: flex; gap: 8px; min-width: 0; padding: 2px 0 0; }
  .best span { white-space: nowrap; }
  .best .mono { overflow: hidden; text-overflow: ellipsis; user-select: text; }
  .table-wrap { flex: 1 1 200px; min-height: 140px; }
  .pick { width: 190px; text-align: right; }
  td { height: 38px; }
  .value { font-size: 15px; }
  tr.moving .value { color: var(--live); font-weight: 700; }
  td button { padding: 3px 12px; }
  form { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; padding-top: 10px; }
  form span { flex: 1 1 100%; }
  form input { flex: 1; }
  .foot { display: flex; gap: 8px; padding-top: 14px; }
</style>
