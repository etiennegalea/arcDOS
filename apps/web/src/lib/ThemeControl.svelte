<script lang="ts">
  import { onMount } from 'svelte';

  let theme = $state('system');

  onMount(() => {
    theme = document.documentElement.dataset.theme ?? 'system';
  });

  function changeTheme(event: Event & { currentTarget: HTMLSelectElement }) {
    theme = event.currentTarget.value;
    const root = document.documentElement;
    if (theme === 'system') delete root.dataset.theme;
    else root.dataset.theme = theme;

    try {
      if (theme === 'system') localStorage.removeItem('arcdos.theme');
      else localStorage.setItem('arcdos.theme', theme);
    } catch {
      // The selected theme still applies for this page.
    }
  }
</script>

<select aria-label="Appearance" title="Appearance" value={theme} onchange={changeTheme}>
  <option value="system">System</option>
  <option value="light">Light</option>
  <option value="dark">Dark</option>
</select>

<style>
  select {
    flex: none;
    min-height: 2rem;
    padding-inline: 0.4rem;
    border: 1px solid var(--drive-border);
    border-radius: 0.48rem;
    background: var(--drive-panel);
    color: var(--drive-text);
    font: inherit;
    cursor: pointer;
  }

  select:hover { background: var(--drive-hover); }
  select:focus-visible { outline: 2px solid var(--drive-accent); outline-offset: 3px; }
</style>
