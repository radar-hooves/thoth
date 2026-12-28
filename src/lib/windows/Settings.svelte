<script lang="ts">
  /**
   * The Settings window: four tabs in the shared desktop frame. It boots its own
   * stores and writes nothing until the person changes something.
   */
  import { onMount } from 'svelte';
  import Mic from '@lucide/svelte/icons/mic';
  import AudioLines from '@lucide/svelte/icons/audio-lines';
  import BookOpen from '@lucide/svelte/icons/book-open';
  import SlidersHorizontal from '@lucide/svelte/icons/sliders-horizontal';
  import Info from '@lucide/svelte/icons/info';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import { WebviewWindow } from '@tauri-apps/api/webviewWindow';
  import { Button } from '@poodle64/ui/button';
  import { SettingsWindow, type SettingsTab } from '@poodle64/ui/settings-window';
  import AboutDialog from '../components/AboutDialog.svelte';
  import WindowControls from '../components/WindowControls.svelte';
  import { configStore } from '../stores/config.svelte';
  import { modelsStore } from '../stores/models.svelte';
  import { settingsStore } from '../stores/settings.svelte';
  import { soundStore } from '../stores/sound.svelte';
  import { applyWindowDecorations } from './settings/decorations';
  import RecordingTab from './settings/RecordingTab.svelte';
  import SpeechTab from './settings/SpeechTab.svelte';
  import WordsTab from './settings/WordsTab.svelte';
  import AppTab from './settings/AppTab.svelte';
  import { applyUiScale } from './settings/ui-scale';
  import { getCurrentWebview } from '@tauri-apps/api/webview';

  const tabs: SettingsTab[] = [
    { id: 'recording', label: 'Recording', icon: Mic, content: RecordingTab },
    { id: 'speech', label: 'Speech', icon: AudioLines, content: SpeechTab },
    { id: 'words', label: 'Words', icon: BookOpen, content: WordsTab },
    { id: 'app', label: 'App', icon: SlidersHorizontal, content: AppTab },
  ];

  const isLinux = /Linux/.test(navigator.userAgent);
  let ready = $state(false);
  let showAbout = $state(false);

  onMount(() => {
    let stopModels = () => {};
    void (async () => {
      await configStore.load();
      void soundStore.load();
      stopModels = await modelsStore.start();
      await settingsStore.initialise();
      ready = true;
      // This window may be created after the setting was chosen.
      await applyUiScale(configStore.general.uiScale, [getCurrentWebview()]);
      if (isLinux) {
        await applyWindowDecorations(configStore.general.windowDecorations, [
          getCurrentWindow(),
          await WebviewWindow.getByLabel('history'),
        ]);
      }
    })().catch((error) => {
      console.error('Settings failed to start:', error);
      ready = true;
    });
    return () => {
      stopModels();
      settingsStore.cleanup();
    };
  });
</script>

{#snippet actions()}
  <Button
    variant="ghost"
    size="icon-sm"
    onclick={() => (showAbout = true)}
    aria-label="About Thoth"
    title="About Thoth"
  >
    <Info />
  </Button>
  {#if isLinux && !configStore.general.windowDecorations}
    <WindowControls />
  {/if}
{/snippet}

{#if ready}
  <SettingsWindow {tabs} {actions} />
{/if}

<AboutDialog open={showAbout} onclose={() => (showAbout = false)} />
