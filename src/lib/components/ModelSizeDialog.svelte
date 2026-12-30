<script lang="ts">
  /** Asks before a model that is likely too big for this machine; it never blocks. */
  import * as AlertDialog from '@poodle64/ui/alert-dialog';
  import type { ModelInfo } from '../stores/models.svelte';

  interface Props {
    /** The model waiting on an answer. */
    model: ModelInfo | null;
    onconfirm: () => void;
    oncancel: () => void;
  }

  let { model, onconfirm, oncancel }: Props = $props();
</script>

<AlertDialog.Root
  open={model !== null}
  onOpenChange={(open) => {
    if (!open) oncancel();
  }}
>
  <AlertDialog.Content>
    <AlertDialog.Header>
      <AlertDialog.Title>{model?.name} may be too big</AlertDialog.Title>
      <AlertDialog.Description>{model?.memory_warning}</AlertDialog.Description>
    </AlertDialog.Header>
    <AlertDialog.Footer>
      <AlertDialog.Cancel>Cancel</AlertDialog.Cancel>
      <AlertDialog.Action onclick={onconfirm}>Use anyway</AlertDialog.Action>
    </AlertDialog.Footer>
  </AlertDialog.Content>
</AlertDialog.Root>
