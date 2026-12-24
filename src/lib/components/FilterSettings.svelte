<script lang="ts">
  import { SettingsGroup } from '@poodle64/ui/settings-window';
  import { SettingsRow } from '@poodle64/ui/settings-row';
  import { Switch } from '@poodle64/ui/switch';
  import { configStore, type AutoSubmit } from '../stores/config.svelte';
  import CompactSelect from '../windows/settings/CompactSelect.svelte';

  const FILTERS = [
    {
      key: 'dictationCleanup',
      label: 'Smart dictation cleanup',
      description: 'Figures, dates, currency, Australian spelling and filler removal',
    },
    { key: 'cleanupPunctuation', label: 'Fix punctuation' },
    { key: 'sentenceCase', label: 'Sentence case' },
    {
      key: 'voiceFormattingCommands',
      label: 'Voice formatting commands',
      description: 'Say "new line" or "new paragraph"',
    },
    { key: 'normaliseWhitespace', label: 'Normalise whitespace' },
  ] as const;

  const SUBMIT: { value: AutoSubmit; label: string }[] = [
    { value: 'off', label: 'Off' },
    { value: 'enter', label: 'Enter' },
    { value: 'ctrl_enter', label: 'Ctrl+Enter' },
    { value: 'cmd_enter', label: 'Cmd+Enter' },
  ];
</script>

<SettingsGroup title="Text tidying & paste">
  {#each FILTERS as filter (filter.key)}
    <SettingsRow
      label={filter.label}
      description={'description' in filter ? filter.description : undefined}
      controlId={filter.key}
    >
      <Switch
        id={filter.key}
        checked={configStore.transcription[filter.key]}
        onCheckedChange={async (on) => {
          configStore.updateTranscription(filter.key, on);
          await configStore.save();
        }}
      />
    </SettingsRow>
  {/each}
  <SettingsRow label="After pasting">
    <label class="text-muted-foreground text-xs" for="trailing-space">Trailing space</label>
    <Switch
      id="trailing-space"
      checked={configStore.transcription.appendTrailingSpace}
      onCheckedChange={async (on) => {
        configStore.updateTranscription('appendTrailingSpace', on);
        await configStore.save();
      }}
    />
    <span class="text-muted-foreground ms-2 text-xs">Submit key</span>
    <CompactSelect
      label="Submit key"
      value={configStore.transcription.autoSubmit}
      options={SUBMIT}
      onchange={async (value) => {
        configStore.updateTranscription('autoSubmit', value as AutoSubmit);
        await configStore.save();
      }}
    />
  </SettingsRow>
</SettingsGroup>
