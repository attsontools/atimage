<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue';
import { darkTheme, NConfigProvider, NMessageProvider, NResult } from 'naive-ui';

import { host } from '@runtime-host';
import { createCompletionInbox } from './frontend/uiLifecycle';
import { publishRecordingResult, requestCaptureMode, requestImageTab, releaseImageResource } from './components/image/appState';
import CaptureOverlay from './components/image/CaptureOverlay.vue';
import CapturePinWindow from './components/image/CapturePinWindow.vue';
import ImageTool from './components/image/ImageTool.vue';
import { darkOverrides, lightOverrides } from './theme';

type Entry = 'main' | 'capture' | 'recording' | 'pin';

const entry = (document.body.dataset.entry ?? 'main') as Entry;
const ready = ref(false);
const failed = ref(false);
const theme = ref(document.documentElement.dataset.theme === 'light' ? 'light' : 'dark');
const naiveTheme = computed(() => theme.value === 'dark' ? darkTheme : null);
const themeOverrides = computed(() => theme.value === 'dark' ? darkOverrides : lightOverrides);
let themeObserver: MutationObserver | undefined;
let removeEvents: (() => void) | undefined;
const completions = createCompletionInbox();
let completedResourceId = '';

onMounted(async () => {
  themeObserver = new MutationObserver(() => {
    theme.value = document.documentElement.dataset.theme === 'light' ? 'light' : 'dark';
  });
  themeObserver.observe(document.documentElement, {
    attributes: true,
    attributeFilter: ['data-theme']
  });
  try {
    await host.ready();
    removeEvents = host.onEvent((event) => {
      if (event.type === 'image.resource.release' && typeof event.resourceId === 'string') {
        completions.release(event.resourceId);
        releaseImageResource(event.resourceId);
      }
      if (entry !== 'main') return;
      const result = completions.accept(event);
      if (result) {
        publishRecordingResult(result);
        if (completedResourceId !== result.resourceId) {
          completedResourceId = result.resourceId;
          requestImageTab('capture');
          requestCaptureMode('recording');
        }
      }
    });
    theme.value = document.documentElement.dataset.theme === 'light' ? 'light' : 'dark';
    ready.value = true;
  } catch {
    failed.value = true;
  }
});

onUnmounted(() => {
  themeObserver?.disconnect();
  removeEvents?.();
  void host.dispose();
});
</script>

<template>
  <n-config-provider :theme="naiveTheme" :theme-overrides="themeOverrides">
    <n-message-provider>
      <main class="image-app" :class="`image-app--${entry}`">
        <ImageTool v-if="ready && entry === 'main'" />
        <CaptureOverlay v-else-if="ready && entry === 'capture'" initial-mode="screenshot" />
        <CaptureOverlay v-else-if="ready && entry === 'recording'" initial-mode="recording" />
        <CapturePinWindow v-else-if="ready && entry === 'pin'" />
        <n-result v-else-if="failed" status="error" title="无法连接图片服务" />
      </main>
    </n-message-provider>
  </n-config-provider>
</template>

<style>
html,
body,
#app,
.image-app {
  width: 100%;
  min-height: 100vh;
  margin: 0;
}

.image-app {
  height: 100vh;
  min-height: 520px;
  background: var(--bg-base);
  color: var(--text);
}

.image-app--capture,
.image-app--recording,
.image-app--pin {
  min-height: 100vh;
  background: transparent;
}
</style>
