<script lang="ts">
  /**
   * Custom window controls for when native decorations are disabled (Linux).
   * Just a close button, doing what the native one does.
   */
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import X from '@lucide/svelte/icons/x';

  async function close() {
    await getCurrentWindow().close();
  }
</script>

<div class="window-controls" style="-webkit-app-region: no-drag; app-region: no-drag">
  <button class="wc-btn wc-close" onclick={close} title="Close">
    <X size={14} />
  </button>
</div>

<style>
  .window-controls {
    display: flex;
    align-items: center;
  }

  /* button.wc-btn for higher specificity than any global `button` reset */
  button.wc-btn {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 28px;
    height: 28px;
    padding: 0;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: var(--muted-foreground);
    cursor: pointer;
    transition:
      background 0.15s,
      color 0.15s;
  }

  button.wc-close:hover {
    background: oklch(0.608 0.209 27);
    color: oklch(1.000 0.000 0);
  }
</style>
