<script lang="ts">
  import { Select as SelectPrimitive } from 'bits-ui';
  import * as Select from '@poodle64/ui/select';

  interface Props {
    value: string;
    options: { value: string; label: string }[];
    onchange: (value: string) => void;
    /** The accessible name. */
    label: string;
    id?: string;
    placeholder?: string;
    disabled?: boolean;
    class?: string;
  }

  let { value, options, onchange, label, id, placeholder, disabled = false, class: className }: Props =
    $props();
</script>

<!-- A select keeps the label it mounted with until its options' identity changes. -->
{#key options.map((o) => o.label).join('\n')}
  <Select.Root type="single" {value} items={options} {disabled} onValueChange={onchange}>
    <Select.Trigger {id} size="sm" class={className} aria-label={label}>
      <span class="min-w-0 truncate"><SelectPrimitive.Value {placeholder} /></span>
    </Select.Trigger>
    <Select.Content>
      {#each options as option (option.value)}
        <Select.Item value={option.value} label={option.label}>{option.label}</Select.Item>
      {/each}
    </Select.Content>
  </Select.Root>
{/key}
