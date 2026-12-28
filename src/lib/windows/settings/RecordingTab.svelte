<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import * as AlertDialog from '@poodle64/ui/alert-dialog';
  import { Button } from '@poodle64/ui/button';
  import { Segmented } from '@poodle64/ui/segmented';
  import { SettingsGroup } from '@poodle64/ui/settings-window';
  import { SettingsRow } from '@poodle64/ui/settings-row';
  import { Switch } from '@poodle64/ui/switch';
  import AudioDeviceSelector from '../../components/AudioDeviceSelector.svelte';
  import ShortcutInput from '../../components/ShortcutInput.svelte';
  import {
    configStore,
    type IndicatorStyle,
    type RecordingMode,
    type ShortcutConfig,
  } from '../../stores/config.svelte';
  import { isLiveModel, modelsStore } from '../../stores/models.svelte';
  import { reportShortcutFailures, type ShortcutConflict } from '../../stores/shortcuts.svelte';
  import { soundStore } from '../../stores/sound.svelte';
  import SetupBanner from './SetupBanner.svelte';

  type ShortcutKey =
    | 'toggleRecording'
    | 'toggleRecordingAlt'
    | 'openHistory'
    | 'copyLast'
    | 'toggleEnhancement'
    | 'cancelRecording';

  const isMac = /Mac/.test(navigator.userAgent);
  /** Only Linux detects calls, so only there does recording start by itself. */
  const detectsCalls = /Linux/.test(navigator.userAgent);

  let acceptingMeetings = $state(false);

  async function setMeetings(on: boolean) {
    configStore.updateMeetings('enabled', on);
    await configStore.save();
  }

  const MODES: { value: RecordingMode; label: string; hint: string }[] = [
    { value: 'toggle', label: 'Toggle', hint: 'Press once to start, again to stop.' },
    {
      value: 'tap_or_hold',
      label: 'Tap or hold',
      hint: 'Tap once to latch; hold to talk and release to stop.',
    },
    { value: 'hold_to_record', label: 'Hold', hint: 'Records for as long as you hold the key.' },
    { value: 'hands_free', label: 'Hands-free', hint: 'Press once to start; a pause ends it.' },
  ];

  /** HANDS_FREE_SILENCE_RANGE in src-tauri/src/config.rs, which clamps whatever arrives. */
  const SILENCE_MIN = 0.8;
  const SILENCE_MAX = 10;

  const STYLES: { value: IndicatorStyle; label: string; glyph: string }[] = [
    { value: 'cursor-dot', label: 'Cursor dot', glyph: '●' },
    { value: 'fixed-float', label: 'Corner', glyph: '▢' },
    { value: 'pill', label: 'Pill', glyph: 'ılı' },
  ];

  const mode = $derived(
    MODES.find((m) => m.value === configStore.shortcuts.recordingMode) ?? MODES[0]
  );
  const liveModelMissing = $derived(
    configStore.transcription.liveWords &&
      modelsStore.models.some((m) => isLiveModel(m) && !m.downloaded)
  );

  /** The backend's default bindings, the only definition of them. */
  let defaults = $state<ShortcutConfig | null>(null);

  onMount(async () => {
    try {
      defaults = (await configStore.loadDefaults()).shortcuts;
    } catch (error) {
      console.error('Failed to load default shortcuts:', error);
    }
  });

  async function bind(key: ShortcutKey, accelerator: string | null) {
    // The primary binding is never unset: clearing it falls back to F13.
    if (key === 'toggleRecording') configStore.updateShortcuts(key, accelerator ?? 'F13');
    else configStore.updateShortcuts(key, accelerator || null);
    await configStore.save();
  }

  /** A change made outside capture mode registers the bindings itself. */
  async function rebind(key: ShortcutKey, accelerator: string | null) {
    await bind(key, accelerator);
    try {
      reportShortcutFailures(await invoke<ShortcutConflict[]>('reregister_shortcuts'));
    } catch (error) {
      console.error('Failed to re-register shortcuts:', error);
    }
  }

  async function setMode(value: RecordingMode) {
    configStore.updateShortcuts('recordingMode', value);
    await configStore.save();
  }

  async function setSilence(secs: number) {
    configStore.updateShortcuts('handsFreeSilenceSecs', secs);
    await configStore.save();
  }

  /** Show the indicator anew so a change applies to a recording under way. */
  async function reshowIndicator(hide: boolean) {
    try {
      const recording = (await invoke<string>('get_pipeline_state')) === 'recording';
      if (hide) await invoke('hide_recording_indicator');
      if (recording && configStore.general.showRecordingIndicator) {
        await invoke('show_recording_indicator');
      }
    } catch (error) {
      console.error('Failed to update the recording indicator:', error);
    }
  }

  async function setIndicatorStyle(style: IndicatorStyle) {
    configStore.updateGeneral('indicatorStyle', style);
    await configStore.save();
    await reshowIndicator(true);
  }

  async function setIndicatorShown(shown: boolean) {
    configStore.updateGeneral('showRecordingIndicator', shown);
    await configStore.save();
    await reshowIndicator(!shown);
  }

  async function setLiveWords(on: boolean) {
    configStore.updateTranscription('liveWords', on);
    if (!(await configStore.save())) return;
    try {
      await invoke('apply_live_words');
    } catch (error) {
      console.error('Failed to apply live words:', error);
    }
  }
</script>

{#snippet key(name: ShortcutKey, label: string)}
  <ShortcutInput
    value={configStore.shortcuts[name] ?? ''}
    {label}
    defaultValue={defaults ? (defaults[name] ?? '') : undefined}
    onchange={(accelerator) => bind(name, accelerator)}
    onclear={() => rebind(name, null)}
    onreset={() => rebind(name, defaults?.[name] ?? null)}
  />
{/snippet}

<SetupBanner />

<AudioDeviceSelector />

<SettingsGroup title="Shortcuts">
  <SettingsRow label="Record">
    {@render key('toggleRecording', 'Record shortcut')}
    <span class="text-muted-foreground text-xs">Alt:</span>
    {@render key('toggleRecordingAlt', 'Alternative record shortcut')}
  </SettingsRow>
  <SettingsRow label="Open History" description="Search past dictations and press Return to paste">
    {@render key('openHistory', 'Open History shortcut')}
  </SettingsRow>
  <SettingsRow label="Quick actions">
    <span class="text-muted-foreground text-xs">Copy last</span>
    {@render key('copyLast', 'Copy last shortcut')}
    <span class="text-muted-foreground ms-2 text-xs">Toggle AI</span>
    {@render key('toggleEnhancement', 'Toggle AI shortcut')}
  </SettingsRow>
  <SettingsRow label="Cancel recording" description="Throws the recording away without pasting">
    {@render key('cancelRecording', 'Cancel recording shortcut')}
  </SettingsRow>
  <SettingsRow
    label="Command-line control"
    description="Allows thoth start, stop, toggle and cancel from a terminal or window manager"
  >
    <Switch
      aria-label="Command-line control"
      checked={configStore.config.integrations.cliControl}
      onCheckedChange={async (on) => {
        configStore.updateIntegrations('cliControl', on);
        await configStore.save();
      }}
    />
  </SettingsRow>
</SettingsGroup>

<SettingsGroup title="Behaviour & feedback">
  <SettingsRow label="Recording mode" description={mode?.hint}>
    <Segmented
      size="sm"
      label="Recording mode"
      options={MODES}
      bind:value={() => configStore.shortcuts.recordingMode, (value) => void setMode(value)}
    />
  </SettingsRow>
  {#if configStore.shortcuts.recordingMode === 'hands_free'}
    <SettingsRow label="Stop after silence">
      <input
        type="range"
        min={SILENCE_MIN}
        max={SILENCE_MAX}
        step="0.1"
        class="accent-primary h-1 w-32 cursor-pointer"
        aria-label="Seconds of silence before recording stops"
        value={configStore.shortcuts.handsFreeSilenceSecs}
        oninput={(e) => setSilence(Number(e.currentTarget.value))}
      />
      <span class="text-muted-foreground w-9 text-right text-xs tabular-nums">
        {configStore.shortcuts.handsFreeSilenceSecs.toFixed(1)}s
      </span>
    </SettingsRow>
  {/if}
  <SettingsRow label="Sound effects">
    {#if soundStore.isEnabled}
      <input
        type="range"
        min="0"
        max="100"
        step="5"
        class="accent-primary h-1 w-24 cursor-pointer"
        aria-label="Sound volume"
        value={Math.round(soundStore.volume * 100)}
        oninput={(e) => soundStore.setVolume(Number(e.currentTarget.value) / 100)}
      />
      <span class="text-muted-foreground w-9 text-right text-xs tabular-nums">
        {Math.round(soundStore.volume * 100)}%
      </span>
    {/if}
    <Switch
      aria-label="Sound effects"
      checked={soundStore.isEnabled}
      disabled={soundStore.isLoading}
      onCheckedChange={(on) => soundStore.setEnabled(on)}
    />
  </SettingsRow>
  <SettingsRow
    label="Fade other audio"
    description="Turns the computer's sound down while you dictate, then back up"
  >
    <Switch
      aria-label="Fade other audio"
      checked={configStore.config.audio.fadeWhileRecording}
      onCheckedChange={async (on) => {
        configStore.updateAudio('fadeWhileRecording', on);
        await configStore.save();
      }}
    />
  </SettingsRow>
  <SettingsRow label="Floating indicator">
    {#if configStore.general.showRecordingIndicator}
      <div class="flex gap-1" role="group" aria-label="Indicator style">
        {#each STYLES as style (style.value)}
          {@const chosen = configStore.general.indicatorStyle === style.value}
          <Button
            variant="outline"
            size="sm"
            class={chosen
              ? 'border-primary/50 dark:border-primary/50 bg-primary/10 dark:bg-primary/10 hover:bg-primary/15 dark:hover:bg-primary/15 font-semibold'
              : 'text-muted-foreground'}
            aria-pressed={chosen}
            onclick={() => setIndicatorStyle(style.value)}
          >
            <span aria-hidden="true" class={chosen ? 'text-primary' : ''}>{style.glyph}</span>
            {style.label}
          </Button>
        {/each}
      </div>
    {/if}
    <Switch
      aria-label="Floating indicator"
      checked={configStore.general.showRecordingIndicator}
      onCheckedChange={setIndicatorShown}
    />
  </SettingsRow>
  {#if isMac}
    <SettingsRow
      label="Show words while speaking"
      description={liveModelMissing ? 'Needs the live words model: download it under Speech.' : undefined}
    >
      <Switch
        aria-label="Show words while speaking"
        checked={configStore.transcription.liveWords}
        onCheckedChange={setLiveWords}
      />
    </SettingsRow>
  {/if}
</SettingsGroup>

<SettingsGroup title="Meetings">
  <SettingsRow
    label="Meeting mode"
    description="Adds a Meetings tab to History that records a call and transcribes it on this computer. Tell others you are recording."
  >
    <Switch
      aria-label="Meeting mode"
      checked={configStore.meetings.enabled}
      onCheckedChange={async (on) => {
        if (on) acceptingMeetings = true;
        else await setMeetings(false);
      }}
    />
  </SettingsRow>
</SettingsGroup>

<AlertDialog.Root bind:open={acceptingMeetings}>
  <AlertDialog.Content>
    <AlertDialog.Header>
      <AlertDialog.Title>Before you turn on Meeting mode</AlertDialog.Title>
      <AlertDialog.Description>
        Thoth records your microphone and your computer's sound, and keeps the audio and transcript
        on this computer.
        {#if detectsCalls}
          It starts by itself whenever a call app or web browser uses the microphone, and stops when
          the microphone is released.
        {/if}
        Recording laws differ by place, and some require everyone's consent. By accepting, you take
        responsibility for telling the others and getting any consent needed.
      </AlertDialog.Description>
    </AlertDialog.Header>
    <AlertDialog.Footer>
      <AlertDialog.Cancel>Cancel</AlertDialog.Cancel>
      <AlertDialog.Action
        onclick={async () => {
          acceptingMeetings = false;
          await setMeetings(true);
        }}
      >
        I accept
      </AlertDialog.Action>
    </AlertDialog.Footer>
  </AlertDialog.Content>
</AlertDialog.Root>
