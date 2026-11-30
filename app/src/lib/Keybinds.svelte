<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type Bind, type BindAction, type BindGroup, type BoundKey, type ListRow } from './api';
  import Icon from './Icon.svelte';
  import KeyButton from './KeyButton.svelte';
  import { capture, type Key } from './keys.svelte';
  import { attempt } from './toast.svelte';

  let {
    entries,
    targets,
    on,
    onturn,
    onsaved,
    onclose,
  }: {
    entries: ListRow[];
    /** Rows selected in the address list: new keys start out acting on these. */
    targets: number[];
    /** Ids of the groups that are on. */
    on: number[];
    onturn: (id: number, on: boolean) => void;
    onsaved: () => void;
    onclose: () => void;
  } = $props();

  const KEY = {
    a: { vk: 0x41, label: 'A' },
    d: { vk: 0x44, label: 'D' },
    e: { vk: 0x45, label: 'E' },
    s: { vk: 0x53, label: 'S' },
    w: { vk: 0x57, label: 'W' },
  };

  let groups = $state<BindGroup[]>([]);
  let loaded = $state(false);
  let pending: Promise<unknown> = Promise.resolve();

  onMount(() => {
    attempt(async () => {
      groups = (await api.getBinds()).groups;
      loaded = true;
    });
  });

  /** Saves in order, and picks up the ids given to new groups. */
  function save() {
    pending = pending.then(() =>
      attempt(async () => {
        const sent = $state.snapshot(groups);
        const saved = await api.setBinds(sent);
        saved.groups.forEach((g, i) => {
          if (groups[i] && !groups[i].id) groups[i].id = g.id;
        });
        onsaved();
      }),
    );
    return pending;
  }

  async function close() {
    if (loaded) await save();
    onclose();
  }

  const bind = (key: BoundKey | null, action: BindAction): Bind => ({
    key: key && { ...key },
    action,
    amount: action === 'set' ? '' : '5',
    targets: [...targets],
  });
  const pairs = {
    x: () => [bind(KEY.a, 'decrease'), bind(KEY.d, 'increase')],
    y: () => [bind(KEY.w, 'increase'), bind(KEY.s, 'decrease')],
  };

  function addGroup(name: string, binds: Bind[]) {
    groups.push({ id: 0, name, toggle: { ...KEY.e }, binds });
    save();
  }

  function addBinds(group: BindGroup, binds: Bind[]) {
    group.binds.push(...binds);
    save();
  }

  const asKey = (key: BoundKey | null) => key && { ...key, ctrl: false, shift: false, alt: false };
  const bound = (key: Key | null) => key && { vk: key.vk, label: key.label };

  const row = (id: number) => entries.find((e) => e.id === id);
  const title = (e: ListRow) => `${e.name}${e.group ? ` (${e.group})` : ''}, ${e.address ?? e.location}`;
  const short = (e: ListRow) => `${e.name} …${(e.address ?? e.location).slice(-4)}`;

  function addTarget(item: Bind, select: HTMLSelectElement) {
    if (select.value === 'all') item.targets = [...new Set([...item.targets, ...targets])];
    else item.targets.push(Number(select.value));
    select.value = '';
    save();
  }

  /** What stops a key from doing anything, if something does. */
  function problem(item: Bind) {
    if (!item.key) return 'Choose a key';
    if (!item.targets.length) return 'Add an address';
    if (item.action === 'set') return item.amount.trim() ? '' : 'Enter the value to set';
    return Number.isFinite(Number(item.amount.replace(',', '.'))) && item.amount.trim() ? '' : 'Enter a speed';
  }

  function escape(event: KeyboardEvent) {
    // A key button waiting for a key handles Escape itself.
    if (event.key === 'Escape' && !capture.active) close();
  }
</script>

<svelte:window onkeydown={escape} />

<div class="backdrop" role="presentation" onclick={(e) => e.target === e.currentTarget && close()}>
  <div class="panel dialog" role="dialog" aria-label="Keybinds">
    <div class="panel-head">
      <h2>Keybinds</h2>
      <span class="spacer"></span>
      <button class="ghost" onclick={close} aria-label="Close"><Icon name="close" /></button>
    </div>
    <p class="dim">
      Hold a key in the game to move a saved value. Keys work only while the game is focused, and the game still
      receives them. Every group starts off.
    </p>

    <div class="groups">
      {#each groups as group, g (group)}
        {@const active = on.includes(group.id)}
        <section class="group" class:active aria-label="Group {group.name}">
          <header>
            <input class="name" aria-label="Group name" placeholder="Group name" bind:value={group.name} onchange={save} />
            <span class="dim">Toggle key</span>
            <KeyButton
              label="Toggle key"
              value={asKey(group.toggle)}
              onchange={(key) => {
                group.toggle = bound(key);
                save();
              }}
            />
            <button class="power" class:on={active} aria-pressed={active} disabled={!group.id} onclick={() => onturn(group.id, !active)}>
              {active ? 'On' : 'Off'}
            </button>
            <span class="spacer"></span>
            <button
              class="ghost"
              aria-label="Delete group"
              title="Delete group"
              onclick={() => {
                groups.splice(g, 1);
                save();
              }}>Delete</button
            >
          </header>

          {#each group.binds as item, i (item)}
            <div class="bind">
              <KeyButton
                label="Key"
                value={asKey(item.key)}
                onchange={(key) => {
                  item.key = bound(key);
                  save();
                }}
              />
              <select aria-label="Action" bind:value={item.action} onchange={save}>
                <option value="increase">Increase</option>
                <option value="decrease">Decrease</option>
                <option value="set">Set to</option>
              </select>
              <label class="amount">
                <input class="mono" aria-label="Amount" bind:value={item.amount} onchange={save} />
                <span class="dim">{item.action === 'set' ? '' : '/ sec'}</span>
              </label>
              <div class="targets">
                {#each item.targets as id, t (id)}
                  {@const entry = row(id)}
                  {#if entry}
                    <span class="chip" title={title(entry)}>
                      {short(entry)}
                      <button
                        class="ghost"
                        aria-label="Take out {entry.name}"
                        onclick={() => {
                          item.targets.splice(t, 1);
                          save();
                        }}><Icon name="close" size={10} /></button
                      >
                    </span>
                  {/if}
                {/each}
                <select aria-label="Add address" value="" onchange={(e) => addTarget(item, e.currentTarget)}>
                  <option value="" disabled>Add address</option>
                  {#if targets.length > 1}<option value="all">All {targets.length} selected</option>{/if}
                  {#each entries.filter((e) => !item.targets.includes(e.id)) as entry (entry.id)}
                    <option value={entry.id}>{title(entry)}</option>
                  {/each}
                </select>
                {#if problem(item)}<span class="warn">{problem(item)}</span>{/if}
              </div>
              <button
                class="ghost danger"
                aria-label="Remove key"
                onclick={() => {
                  group.binds.splice(i, 1);
                  save();
                }}><Icon name="close" size={12} /></button
              >
            </div>
          {/each}

          <footer>
            <button onclick={() => addBinds(group, [bind(null, 'increase')])}><Icon name="plus" size={12} />Key</button>
            <button onclick={() => addBinds(group, pairs.x())}><Icon name="plus" size={12} />A / D pair</button>
            <button onclick={() => addBinds(group, pairs.y())}><Icon name="plus" size={12} />W / S pair</button>
          </footer>
        </section>
      {/each}
      {#if loaded && !groups.length}
        <div class="empty">
          No keybinds yet. {targets.length
            ? `A new group will act on the ${targets.length} selected address${targets.length > 1 ? 'es' : ''}.`
            : 'Tip: select rows in the address list first, and a new group starts with them.'}
        </div>
      {/if}
    </div>

    <div class="new">
      <span class="dim">New group</span>
      <button class="primary" disabled={!loaded} onclick={() => addGroup('Left / right', pairs.x())}>Left / right (A, D)</button>
      <button disabled={!loaded} onclick={() => addGroup('Up / down', pairs.y())}>Up / down (W, S)</button>
      <button disabled={!loaded} onclick={() => addGroup('New group', [])}>Empty</button>
    </div>
  </div>
</div>

<style>
  .dialog { width: min(800px, 96vw); height: min(600px, 90vh); padding: 12px 14px 14px; }
  p { margin: 0; padding-bottom: 10px; max-width: 75ch; }
  .groups { flex: 1; min-height: 0; overflow: auto; display: grid; gap: 10px; align-content: start; }
  .group { border: 1px solid var(--line); background: var(--panel); padding: 10px; display: grid; gap: 7px; }
  .group.active { border-color: var(--live); }
  header, footer, .new { display: flex; align-items: center; gap: 8px; }
  header { padding-bottom: 6px; border-bottom: 1px solid var(--line); }
  .name { width: 180px; font-weight: 600; }
  .power { min-width: 62px; }
  .power.on { background: var(--live); border-color: var(--live); color: var(--on-live); font-weight: 600; }
  .bind { display: grid; grid-template-columns: 90px 104px 118px minmax(0, 1fr) auto; align-items: center; gap: 8px; }
  .amount { display: flex; align-items: center; gap: 4px; }
  .amount input { width: 100%; }
  .amount span { white-space: nowrap; }
  .targets { display: flex; flex-wrap: wrap; align-items: center; gap: 5px; }
  .targets select { width: 118px; padding: 2px 4px; }
  .chip { display: inline-flex; align-items: center; gap: 2px; background: var(--raised); border: 1px solid var(--line); border-radius: 3px; padding-left: 8px; font-size: 13px; }
  .chip button { padding: 3px 5px; }
  .warn { color: var(--warn); }
  footer button { padding: 3px 9px; }
  .new { padding-top: 12px; }
</style>
