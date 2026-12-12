<script lang="ts">
  import { onMount } from 'svelte';
  import Icon from './files/Icon.svelte';

  const themes = {
    system: { label: 'System', icon: 'monitor' },
    light: { label: 'Light', icon: 'sun' },
    dark: { label: 'Dark', icon: 'moon' }
  } as const;
  type Theme = keyof typeof themes;
  const options = ['system', 'light', 'dark'] as const;

  let theme = $state<Theme>('system');
  let expanded = $state(false);
  let picker: HTMLDivElement;
  let trigger: HTMLButtonElement;

  onMount(() => {
    const root = document.documentElement;
    const sync = () => {
      const saved = root.dataset.theme;
      theme = saved === 'light' || saved === 'dark' ? saved : 'system';
    };
    sync();
    const observer = new MutationObserver(sync);
    observer.observe(root, { attributes: true, attributeFilter: ['data-theme'] });
    return () => observer.disconnect();
  });

  function changeTheme(value: Theme) {
    theme = value;
    const root = document.documentElement;
    if (theme === 'system') delete root.dataset.theme;
    else root.dataset.theme = theme;

    try {
      if (theme === 'system') localStorage.removeItem('arcdos.theme');
      else localStorage.setItem('arcdos.theme', theme);
    } catch {
      // The selected theme still applies for this page.
    }
    closePicker();
  }

  function closePicker() {
    expanded = false;
    trigger.focus();
  }

  function dismiss(event: PointerEvent | FocusEvent) {
    if (expanded && event.target instanceof Node && !picker.contains(event.target)) expanded = false;
  }

  function escape(event: KeyboardEvent) {
    if (expanded && event.key === 'Escape') {
      event.preventDefault();
      closePicker();
    }
  }
</script>

<svelte:window onpointerdown={dismiss} onfocusin={dismiss} />

<div class="theme-picker" bind:this={picker}>
  <button type="button" bind:this={trigger} aria-label={`Appearance: ${themes[theme].label}`}
    title={`Appearance: ${themes[theme].label}`} aria-expanded={expanded} onclick={() => { expanded = !expanded; }}
    onkeydown={escape}>
    <Icon name={themes[theme].icon} size={17} />
    <Icon name="chevron-down" size={12} />
  </button>
  {#if expanded}
    <div class="theme-options" role="group" aria-label="Appearance options">
      {#each options as option (option)}
        <button type="button" aria-label={themes[option].label} title={themes[option].label}
          aria-pressed={theme === option} onclick={() => changeTheme(option)} onkeydown={escape}>
          <Icon name={themes[option].icon} size={17} />
        </button>
      {/each}
    </div>
  {/if}
</div>

<style>
  .theme-picker { position: relative; flex: none; }
  button {
    display: flex;
    flex: none;
    align-items: center;
    justify-content: center;
    gap: 0.22rem;
    min-width: 2rem;
    min-height: 2rem;
    box-sizing: border-box;
    padding: 0.25rem 0.42rem;
    border: 1px solid var(--drive-border);
    border-radius: 0.48rem;
    background: var(--drive-panel);
    color: var(--drive-text);
    font: inherit;
    cursor: pointer;
  }

  button:hover { background: var(--drive-hover); }
  button:focus-visible { outline: 2px solid var(--drive-accent); outline-offset: 2px; }

  .theme-options {
    position: absolute;
    z-index: 8;
    inset: calc(100% + 0.35rem) 0 auto auto;
    display: flex;
    gap: 0.25rem;
    padding: 0.25rem;
    border: 1px solid var(--drive-border);
    border-radius: 0.55rem;
    background: var(--drive-panel);
    box-shadow: 0 0.45rem 1.4rem var(--drive-shadow);
  }

  .theme-options button { border-color: transparent; }
  .theme-options button[aria-pressed='true'] {
    border-color: var(--drive-accent);
    background: var(--drive-selected);
    color: var(--drive-accent-text);
  }
</style>
