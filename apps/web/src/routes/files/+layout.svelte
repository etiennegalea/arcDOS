<script lang="ts">
  import type { Snippet } from 'svelte';
  import Workspace from '../../lib/files/Workspace.svelte';
  import '../../../../../deploy/keycloak/themes/arcdos/login/resources/js/arcdos-flow.js';
  import './workspace.css';
  let { children }: { children: Snippet } = $props();
</script>

<Workspace />
{@render children()}
