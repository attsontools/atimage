<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { host } from '@runtime-host';
import {
  NAlert,
  NButton,
  NRadioButton,
  NRadioGroup,
  NSelect,
  NSwitch,
  useMessage
} from 'naive-ui';
import SystemShortcutNotice from '../ui/SystemShortcutNotice.vue';
import SystemShortcutSetup from '../ui/SystemShortcutSetup.vue';
import { formatShortcutForDisplay, keyEventToShortcut } from '../image/shortcut';
import { discardRecordingResource, publishRecordingResult, retainRecordingResource, usePendingRecordingResult, type RecordingResult } from '../image/appState';
import { createResourceSlot } from '../../frontend/uiLifecycle';
import {
  buildRecordingFileName,
  formatRecordingDuration,
  formatRecordingSize,
  selectRecordingProfile,
  type RecordingProfile
} from './recording';

type RecorderStatus = 'idle' | 'selecting' | 'recording' | 'paused' | 'stopping' | 'completed' | 'error';

interface RecordingShortcutInfo {
  shortcut: string;
  defaultShortcut: string;
  unavailableReason: string | null;
  systemShortcutCommand: string | null;
  registrationError?: string | null;
}

interface NativeRecordingCapabilities {
  supported: boolean;
  systemAudioSupported: boolean;
  microphoneSupported: boolean;
}

const props = withDefaults(defineProps<{
  shortcutTrigger?: number;
}>(), {
  shortcutTrigger: 0
});

const emit = defineEmits<{
  'busy-change': [busy: boolean];
}>();

const message = useMessage();
const previewEl = ref<HTMLVideoElement | null>(null);
const status = ref<RecorderStatus>('idle');
const profile = ref<RecordingProfile | null>(null);
const capabilitiesLoaded = ref(false);
const nativeRecordingSupported = ref(false);
const nativeAudioSupported = ref(false);
const nativeMicrophoneSupported = ref(false);
const frameRate = ref(30);
const resolution = ref('original');
const systemAudio = ref(true);
const microphone = ref(false);
const elapsedMs = ref(0);
const bytesWritten = ref(0);
const sourceLabel = ref('');
const savedName = ref('');
const recordingResourceId = ref('');
const previewUrl = ref('');
const previewReady = ref(false);
const previewPlaying = ref(false);
const previewError = ref('');
const errorMessage = ref('');
const saving = ref(false);
const shortcutInfo = ref<RecordingShortcutInfo>({
  shortcut: '',
  defaultShortcut: 'CommandOrControl+Shift+R',
  unavailableReason: null,
  systemShortcutCommand: null
});
const shortcutEditing = ref(false);
const shortcutRaw = ref('');
const shortcutError = ref('');
const shortcutRegisterError = ref('');
const shortcutRecorderEl = ref<HTMLDivElement | null>(null);
const pendingRecordingResult = usePendingRecordingResult();

let disposing = false;
let removeHostEvents: (() => void) | null = null;
const previewResource = createResourceSlot();

const nativeProfile: RecordingProfile = {
  mimeType: 'video/webm;codecs=vp8',
  extension: 'webm',
  label: 'WebM (VP8)'
};
const activeProfile = computed(() => profile.value ?? (nativeRecordingSupported.value ? nativeProfile : null));
const supported = computed(() => capabilitiesLoaded.value && (nativeRecordingSupported.value
  || (profile.value !== null && !!navigator.mediaDevices?.getDisplayMedia)));
const busy = computed(() => ['selecting', 'recording', 'paused', 'stopping'].includes(status.value));
const elapsedLabel = computed(() => formatRecordingDuration(elapsedMs.value));
const sizeLabel = computed(() => formatRecordingSize(bytesWritten.value));
const shortcutLabel = computed(() => formatShortcutForDisplay(shortcutInfo.value.shortcut));
const shortcutRecordingLabel = computed(() =>
  shortcutRaw.value ? formatShortcutForDisplay(shortcutRaw.value) : ''
);
const shortcutChanged = computed(
  () => !!shortcutRaw.value && shortcutRaw.value !== shortcutInfo.value.shortcut
);
const shortcutIsDefault = computed(
  () => shortcutInfo.value.shortcut === shortcutInfo.value.defaultShortcut
);
const statusLabel = computed(() => {
  switch (status.value) {
    case 'selecting': return '等待选择屏幕';
    case 'recording': return '录制中';
    case 'paused': return '已暂停';
    case 'stopping': return '正在处理';
    case 'completed': return savedName.value ? '已保存' : '录制完成';
    case 'error': return '录制失败';
    default: return '准备就绪';
  }
});

const resolutionOptions = [
  { label: '原始尺寸', value: 'original' },
  { label: '1080p', value: '1080' },
  { label: '720p', value: '720' }
];

watch(busy, (value) => emit('busy-change', value), { immediate: true });
watch(() => props.shortcutTrigger, (value, previous) => {
  if (value > 0 && value !== previous) void toggleRecordingFromShortcut();
});

async function loadRecordingShortcut() {
  try {
    shortcutInfo.value = await host.request<RecordingShortcutInfo>('image.recording.shortcut.get');
    shortcutRegisterError.value = shortcutInfo.value.registrationError ?? '';
  } catch (error) {
    console.warn('[recording] load shortcut failed', error);
    shortcutRegisterError.value = '';
  }
}

async function loadNativeRecordingCapabilities() {
  try {
    const capabilities = await host.request<NativeRecordingCapabilities>('image.recording.capabilities');
    nativeRecordingSupported.value = capabilities.supported;
    nativeAudioSupported.value = capabilities.systemAudioSupported;
    nativeMicrophoneSupported.value = capabilities.microphoneSupported;
    if (!capabilities.systemAudioSupported) systemAudio.value = false;
    if (!capabilities.microphoneSupported) microphone.value = false;
  } catch {
    nativeRecordingSupported.value = false;
    nativeAudioSupported.value = true;
    nativeMicrophoneSupported.value = true;
  } finally {
    capabilitiesLoaded.value = true;
  }
}

function startShortcutEdit() {
  shortcutEditing.value = true;
  shortcutRaw.value = '';
  shortcutError.value = '';
  nextTick(() => shortcutRecorderEl.value?.focus());
}

function cancelShortcutEdit() {
  shortcutEditing.value = false;
  shortcutRaw.value = '';
  shortcutError.value = '';
}

function onShortcutKeydown(event: KeyboardEvent) {
  event.preventDefault();
  event.stopPropagation();
  const shortcut = keyEventToShortcut(event);
  if (!shortcut) {
    shortcutRaw.value = '';
    shortcutError.value = '需要至少一个修饰键（⌘ / Ctrl / Shift / Alt）和一个字母、数字或功能键';
    return;
  }
  shortcutRaw.value = shortcut;
  shortcutError.value = '';
}

async function applyRecordingShortcut() {
  if (!shortcutRaw.value) return;
  try {
    shortcutInfo.value = await host.request<RecordingShortcutInfo>('image.recording.shortcut.set', {
      shortcut: shortcutRaw.value
    });
    shortcutEditing.value = false;
    shortcutRaw.value = '';
    shortcutRegisterError.value = shortcutInfo.value.registrationError ?? '';
    message.success(`已切换到 ${shortcutLabel.value}`);
  } catch (error) {
    shortcutError.value = String(error);
  }
}

async function restoreRecordingShortcut() {
  try {
    shortcutInfo.value = await host.request<RecordingShortcutInfo>('image.recording.shortcut.set', {
      shortcut: shortcutInfo.value.defaultShortcut
    });
    shortcutRegisterError.value = shortcutInfo.value.registrationError ?? '';
    message.success(`已恢复默认 ${shortcutLabel.value}`);
  } catch (error) {
    message.error(String(error));
  }
}

async function loadRecordingPreview(resourceUrl: string) {
  previewReady.value = false;
  previewPlaying.value = false;
  previewError.value = '';
  previewUrl.value = resourceUrl;
  await nextTick();
  previewEl.value?.load();
}

function onPreviewLoadedMetadata() {
  const video = previewEl.value;
  if (!video) return;
  previewReady.value = true;
  previewError.value = '';
  if (elapsedMs.value === 0 && Number.isFinite(video.duration)) elapsedMs.value = Math.round(video.duration * 1000);
  if (video.duration > 0 && video.currentTime === 0) {
    video.currentTime = Math.min(0.01, video.duration);
  }
}

function onPreviewError() {
  const code = previewEl.value?.error?.code;
  previewReady.value = false;
  previewPlaying.value = false;
  previewError.value = code === MediaError.MEDIA_ERR_SRC_NOT_SUPPORTED
    ? '当前系统无法解码这段录屏，可先保存后使用系统播放器打开'
    : '预览加载失败，可先保存录屏后重试';
}

async function togglePreviewPlayback() {
  const video = previewEl.value;
  if (!video || !previewUrl.value) return;
  if (!video.paused) {
    video.pause();
    return;
  }
  try {
    await video.play();
  } catch (error) {
    previewError.value = `无法播放预览：${String(error)}`;
  }
}

async function startRecording() {
  errorMessage.value = '';
  status.value = 'selecting';
  savedName.value = '';
  try {
    await host.openWindow('recording-overlay', {
      source: 'main',
      recordingOptions: {
        resolution: resolution.value,
        frameRate: frameRate.value,
        systemAudio: systemAudio.value,
        microphone: microphone.value
      }
    });
  } catch (error) {
    errorMessage.value = String(error);
    status.value = 'error';
    return;
  }
  status.value = 'idle';
}

async function applyOverlayResult(result: RecordingResult) {
  if (disposing || previewResource.isReleased(result.resourceId)) return;
  if (recordingResourceId.value !== result.resourceId) savedName.value = '';
  if (recordingResourceId.value && recordingResourceId.value !== result.resourceId) discardCachedRecording();
  previewResource.replace(result);
  recordingResourceId.value = result.resourceId;
  profile.value = { mimeType: `video/${result.extension}`, extension: result.extension, label: result.extension.toUpperCase() };
  bytesWritten.value = result.size;
  sourceLabel.value = result.sourceLabel;
  elapsedMs.value = result.elapsedMs;
  status.value = 'completed';
  await loadRecordingPreview(result.resourceUrl);
}

function drainOverlayResult() {
  const result = pendingRecordingResult.consume();
  if (result) void applyOverlayResult(result);
}

async function saveCompletedRecording() {
  const selectedProfile = activeProfile.value;
  if (!selectedProfile || !recordingResourceId.value || saving.value) return;
  const resourceId = recordingResourceId.value;
  const release = retainRecordingResource(resourceId);
  saving.value = true;
  try {
    const fileName = buildRecordingFileName(new Date(), selectedProfile.extension);
    const target = await host.pickSavePath({ suggestedName: fileName });
    if (!target) return;

    const saved = await host.request<{ name: string; byteLength: number }>('image.recording.save', {
      resourceId,
      outputToken: target.token
    });
    if (!disposing && recordingResourceId.value === resourceId) {
      savedName.value = saved.name;
      bytesWritten.value = saved.byteLength;
    }
    if (!disposing) message.success('录屏已保存');
  } catch (error) {
    if (!disposing) message.error(String(error));
  } finally {
    release();
    saving.value = false;
  }
}

function discardCachedRecording() {
  const resourceId = recordingResourceId.value;
  recordingResourceId.value = '';
  if (previewEl.value) {
    previewEl.value.pause();
    previewEl.value.removeAttribute('src');
    previewEl.value.load();
  }
  previewUrl.value = '';
  previewResource.clear();
  previewReady.value = false;
  previewPlaying.value = false;
  previewError.value = '';
  if (resourceId) discardRecordingResource(resourceId, () => {
    void host.request('image.recording.discard', { resourceId }).catch(() => {});
  });
}

async function pauseRecording() {
  await host.openWindow('recording-overlay');
}

async function resumeRecording() {
  await host.openWindow('recording-overlay');
}

async function stopRecording() {
  await host.openWindow('recording-overlay');
}

function resetRecording() {
  discardCachedRecording();
  status.value = 'idle';
  savedName.value = '';
  previewUrl.value = '';
  sourceLabel.value = '';
  elapsedMs.value = 0;
  bytesWritten.value = 0;
  errorMessage.value = '';
}

async function toggleRecordingFromShortcut() {
  if (status.value === 'recording' || status.value === 'paused') {
    await stopRecording();
    return;
  }
  if (status.value === 'selecting' || status.value === 'stopping' || saving.value) return;
  if (status.value === 'completed' || status.value === 'error') {
    resetRecording();
    await nextTick();
  }
  await startRecording();
}

onMounted(() => {
  void loadRecordingShortcut();
  void loadNativeRecordingCapabilities();
  if (typeof MediaRecorder !== 'undefined') {
    profile.value = selectRecordingProfile((mimeType) => MediaRecorder.isTypeSupported(mimeType));
  }
  drainOverlayResult();
  removeHostEvents = host.onEvent((event) => {
    if (event.type === 'image.resource.release' && event.resourceId === recordingResourceId.value) {
      previewResource.release(recordingResourceId.value);
      recordingResourceId.value = '';
      previewUrl.value = '';
      previewReady.value = false;
      previewPlaying.value = false;
      status.value = 'idle';
    }
  });
});

watch(pendingRecordingResult.pending, (result) => {
  if (result) drainOverlayResult();
});

onBeforeUnmount(() => {
  disposing = true;
  removeHostEvents?.();
  removeHostEvents = null;
  if (recordingResourceId.value) {
    const retained = publishRecordingResult({
      resourceId: recordingResourceId.value, resourceUrl: previewUrl.value,
      name: savedName.value || `recording.${activeProfile.value?.extension ?? 'webm'}`,
      extension: activeProfile.value?.extension ?? 'webm', size: bytesWritten.value,
      sourceLabel: sourceLabel.value, elapsedMs: elapsedMs.value
    }, true);
    if (retained || pendingRecordingResult.pending.value?.resourceUrl === previewResource.current?.resourceUrl) {
      previewResource.detach();
    }
  }
  previewResource.clear();
});
</script>

<template>
  <div class="recording-tool">
    <header class="recording-toolbar">
      <div class="recording-state">
        <span v-if="status === 'recording'" class="record-dot" aria-hidden="true"></span>
        <span class="state-label">{{ statusLabel }}</span>
        <span v-if="busy || status === 'completed'" class="mono metric">{{ elapsedLabel }}</span>
        <span v-if="bytesWritten" class="mono metric">{{ sizeLabel }}</span>
      </div>

      <div class="recording-actions">
        <n-button v-if="status === 'completed'" size="small" type="primary" :loading="saving" @click="saveCompletedRecording">
          <template #icon>
            <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 3v12M7 10l5 5 5-5M4 20h16" fill="none" /></svg>
          </template>
          {{ savedName ? '另存为' : '保存' }}
        </n-button>
        <n-button v-if="status === 'completed' || status === 'error'" size="small" secondary @click="resetRecording">
          新建录制
        </n-button>
      </div>
    </header>

    <div class="recording-body">
      <main class="preview-area">
        <div class="preview-stage">
          <video
            v-show="status === 'completed' || (!nativeRecordingSupported && (status === 'recording' || status === 'paused'))"
            ref="previewEl"
            :src="previewUrl || undefined"
            :controls="status === 'completed'"
            :muted="status !== 'completed'"
            preload="metadata"
            playsinline
            @loadedmetadata="onPreviewLoadedMetadata"
            @canplay="previewReady = true"
            @play="previewPlaying = true"
            @pause="previewPlaying = false"
            @ended="previewPlaying = false"
            @error="onPreviewError"
          ></video>

          <button
            v-if="status === 'completed' && previewUrl && !previewPlaying && !previewError"
            class="preview-play-button"
            type="button"
            :disabled="!previewReady"
            :title="previewReady ? '播放预览' : '正在加载预览'"
            :aria-label="previewReady ? '播放预览' : '正在加载预览'"
            @click="togglePreviewPlayback"
          >
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <polygon points="8 5 19 12 8 19" />
            </svg>
          </button>

          <div v-if="status === 'completed' && previewError" class="preview-error">
            <span>{{ previewError }}</span>
            <n-button size="small" secondary @click="togglePreviewPlayback">重试播放</n-button>
          </div>

          <div v-if="status === 'idle'" class="stage-empty">
            <svg class="stage-icon" viewBox="0 0 24 24" aria-hidden="true">
              <rect x="3" y="4" width="18" height="14" rx="2" />
              <path d="M8 22h8M12 18v4" />
              <circle cx="12" cy="11" r="3" />
            </svg>
            <n-button type="primary" :disabled="!supported" @click="startRecording">
              选择屏幕并录制
            </n-button>
          </div>

          <div v-else-if="status === 'selecting' || status === 'stopping'" class="stage-empty">
            <span class="stage-status">{{ statusLabel }}</span>
          </div>

          <div
            v-else-if="nativeRecordingSupported && (status === 'recording' || status === 'paused')"
            class="stage-empty"
          >
            <span class="stage-status">{{ sourceLabel }}</span>
          </div>

          <div v-else-if="status === 'error'" class="stage-empty error-state">
            <span>录制未完成</span>
          </div>

          <div v-if="status === 'recording' || status === 'paused'" class="live-badge">
            {{ status === 'paused' ? 'PAUSED' : 'REC' }}
          </div>

          <div v-if="status === 'recording' || status === 'paused'" class="recording-dock">
            <span class="dock-timer mono">{{ elapsedLabel }}</span>
            <span class="dock-separator" aria-hidden="true"></span>
            <button
              v-if="status === 'recording'"
              class="dock-button"
              type="button"
              title="暂停"
              aria-label="暂停录制"
              @click="pauseRecording"
            >
              <svg viewBox="0 0 24 24" aria-hidden="true">
                <rect x="6" y="4" width="4" height="16" />
                <rect x="14" y="4" width="4" height="16" />
              </svg>
            </button>
            <button
              v-else
              class="dock-button"
              type="button"
              title="继续"
              aria-label="继续录制"
              @click="resumeRecording"
            >
              <svg viewBox="0 0 24 24" aria-hidden="true">
                <polygon points="7 4 20 12 7 20" />
              </svg>
            </button>
            <button
              class="dock-button stop-button"
              type="button"
              title="停止"
              aria-label="停止录制"
              @click="stopRecording"
            >
              <svg viewBox="0 0 24 24" aria-hidden="true">
                <rect x="5" y="5" width="14" height="14" rx="1" />
              </svg>
            </button>
          </div>
        </div>

        <n-alert v-if="!supported" type="warning" :bordered="false">
          当前系统 WebView 不支持屏幕录制。请升级系统 WebView 后重试。
        </n-alert>
        <n-alert v-else-if="errorMessage" type="error" :bordered="false">
          {{ errorMessage }}
        </n-alert>
      </main>

      <aside class="recording-settings">
        <section class="setting-section">
          <h3>画面</h3>
          <label class="setting-field">
            <span>分辨率</span>
            <n-select v-model:value="resolution" size="small" :options="resolutionOptions" :disabled="busy" />
          </label>
          <label class="setting-field">
            <span>帧率</span>
            <n-radio-group v-model:value="frameRate" size="small" :disabled="busy">
              <n-radio-button :value="30">30 FPS</n-radio-button>
              <n-radio-button :value="60">60 FPS</n-radio-button>
            </n-radio-group>
          </label>
        </section>

        <section class="setting-section">
          <h3>音频</h3>
          <label class="switch-row">
            <span>系统音频</span>
            <n-switch
              v-model:value="systemAudio"
              size="small"
              :disabled="busy || !nativeAudioSupported"
              :title="nativeAudioSupported ? undefined : 'Wayland 原生录屏暂不支持系统音频'"
            />
          </label>
          <label class="switch-row">
            <span>麦克风</span>
            <n-switch
              v-model:value="microphone"
              size="small"
              :disabled="busy || !nativeMicrophoneSupported"
              :title="nativeMicrophoneSupported ? undefined : '当前平台暂不支持麦克风'"
            />
          </label>
        </section>

        <section class="setting-section shortcut-section">
          <div class="setting-title-row">
            <h3>全局快捷键</h3>
            <span v-if="!shortcutEditing && shortcutLabel" class="shortcut-key mono">
              {{ shortcutLabel }}
            </span>
          </div>

          <n-alert
            v-if="shortcutRegisterError && !shortcutInfo.unavailableReason"
            type="error"
            :bordered="false"
          >
            {{ shortcutRegisterError }}
          </n-alert>

          <SystemShortcutNotice
            v-if="shortcutInfo.unavailableReason"
            :title="shortcutInfo.unavailableReason"
          >
            <SystemShortcutSetup
              v-if="shortcutInfo.systemShortcutCommand"
              :command="shortcutInfo.systemShortcutCommand"
              copy-success="录屏命令已复制"
            />
          </SystemShortcutNotice>

          <div v-else-if="!shortcutEditing" class="shortcut-actions">
            <n-button size="small" secondary @click="startShortcutEdit">修改</n-button>
            <n-button
              v-if="!shortcutIsDefault"
              size="small"
              secondary
              @click="restoreRecordingShortcut"
            >
              恢复默认
            </n-button>
          </div>

          <div v-else class="shortcut-editor">
            <div
              ref="shortcutRecorderEl"
              class="shortcut-recorder"
              tabindex="0"
              @keydown="onShortcutKeydown"
            >
              <span v-if="shortcutRaw" class="mono">{{ shortcutRecordingLabel }}</span>
              <span v-else>请按下组合键</span>
            </div>
            <n-alert v-if="shortcutError" type="warning" :bordered="false">
              {{ shortcutError }}
            </n-alert>
            <div class="shortcut-actions">
              <n-button size="small" secondary @click="cancelShortcutEdit">取消</n-button>
              <n-button
                size="small"
                type="primary"
                :disabled="!shortcutChanged"
                @click="applyRecordingShortcut"
              >
                保存
              </n-button>
            </div>
          </div>
        </section>

        <section class="setting-section output-section">
          <h3>输出</h3>
          <div class="output-row">
            <span>格式</span>
            <span class="mono">{{ profile?.label ?? '不可用' }}</span>
          </div>
          <div v-if="sourceLabel" class="output-row">
            <span>来源</span>
            <span class="output-value">{{ sourceLabel }}</span>
          </div>
          <div v-if="savedName" class="saved-path mono" :title="savedName">{{ savedName }}</div>
          <div v-else-if="status === 'completed'" class="output-row">
            <span>文件</span>
            <span>尚未保存</span>
          </div>
        </section>
      </aside>
    </div>
  </div>
</template>

<style scoped>
.recording-tool {
  height: 100%;
  min-height: 0;
  display: flex;
  flex-direction: column;
  background: var(--bg-base);
}

.recording-toolbar {
  min-height: 52px;
  padding: 8px 16px;
  border-bottom: 1px solid var(--line);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 16px;
}

.recording-state,
.recording-actions {
  display: flex;
  align-items: center;
  gap: 10px;
}

.record-dot {
  width: 8px;
  height: 8px;
  border-radius: var(--radius-pill);
  background: var(--error);
  animation: record-pulse 1.2s ease-in-out infinite;
}

.state-label { font-size: var(--fs-sm); color: var(--text); }
.metric { font-size: var(--fs-xs); color: var(--text-muted); }

.recording-actions svg {
  width: 14px;
  height: 14px;
  fill: currentColor;
  stroke: currentColor;
  stroke-width: 1.5;
  stroke-linecap: round;
  stroke-linejoin: round;
}

.recording-body {
  flex: 1;
  min-height: 0;
  display: grid;
  grid-template-columns: minmax(0, 1fr) 280px;
}

.preview-area {
  min-width: 0;
  padding: 16px;
  overflow: auto;
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.preview-stage {
  position: relative;
  flex: 1;
  min-height: 280px;
  display: grid;
  place-items: center;
  overflow: hidden;
  background: var(--bg-elevated);
  border: 1px solid var(--line);
  border-radius: var(--radius-md);
}

.preview-stage video {
  width: 100%;
  height: 100%;
  max-height: calc(100vh - 190px);
  object-fit: contain;
  background: var(--bg-base);
}

.preview-play-button {
  position: absolute;
  width: 52px;
  height: 52px;
  display: grid;
  place-items: center;
  padding: 0;
  border: 1px solid var(--line-strong);
  border-radius: var(--radius-pill);
  background: var(--bg-overlay);
  color: var(--text);
  box-shadow: var(--shadow-pop);
  cursor: pointer;
}

.preview-play-button:hover:not(:disabled) {
  border-color: var(--accent);
  color: var(--accent);
}

.preview-play-button:disabled {
  cursor: wait;
  opacity: 0.55;
}

.preview-play-button svg {
  width: 22px;
  height: 22px;
  margin-left: 2px;
  fill: currentColor;
}

.preview-error {
  position: absolute;
  inset: 0;
  display: grid;
  place-content: center;
  justify-items: center;
  gap: 12px;
  padding: 24px;
  background: var(--bg-base);
  color: var(--text-muted);
  font-size: var(--fs-sm);
  text-align: center;
}

.stage-empty {
  display: grid;
  justify-items: center;
  gap: 18px;
  color: var(--text-muted);
}

.stage-icon {
  width: 58px;
  height: 58px;
  fill: none;
  stroke: var(--text-faint);
  stroke-width: 1.4;
  stroke-linecap: round;
  stroke-linejoin: round;
}

.stage-status { font-size: var(--fs-sm); }
.error-state { color: var(--error); }

.live-badge {
  position: absolute;
  top: 12px;
  left: 12px;
  padding: 3px 7px;
  border-radius: var(--radius-sm);
  background: var(--error-soft);
  color: var(--error);
  font-family: var(--font-mono);
  font-size: var(--fs-xxs);
  font-weight: 700;
}

.recording-dock {
  position: absolute;
  bottom: 16px;
  left: 50%;
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 6px;
  border: 1px solid var(--line-strong);
  border-radius: var(--radius-lg);
  background: var(--bg-overlay);
  box-shadow: var(--shadow-pop);
  transform: translateX(-50%);
}

.dock-timer {
  min-width: 68px;
  padding: 0 8px;
  color: var(--text);
  text-align: center;
  font-size: var(--fs-xs);
}

.dock-separator { width: 1px; height: 22px; background: var(--line-strong); }

.dock-button {
  width: 32px;
  height: 32px;
  display: grid;
  place-items: center;
  padding: 0;
  border: 0;
  border-radius: var(--radius);
  background: transparent;
  color: var(--text);
  cursor: pointer;
  transition: background var(--motion-fast), color var(--motion-fast);
}

.dock-button:hover { background: var(--bg-elev-2); }
.dock-button.stop-button { background: var(--error); color: var(--text); }
.dock-button.stop-button:hover { background: var(--error); }
.dock-button svg {
  width: 15px;
  height: 15px;
  fill: currentColor;
  stroke: currentColor;
  stroke-width: 1.5;
}

.recording-settings {
  border-left: 1px solid var(--line);
  background: var(--bg-elevated);
  overflow: auto;
}

.setting-section {
  padding: 16px;
  border-bottom: 1px solid var(--line);
  display: grid;
  gap: 14px;
}

.setting-section h3 {
  margin: 0;
  color: var(--text);
  font-size: var(--fs-sm);
  font-weight: 600;
}

.setting-title-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
}

.shortcut-key {
  padding: 3px 7px;
  border: 1px solid var(--line-strong);
  border-bottom-width: 2px;
  border-radius: var(--radius-sm);
  background: var(--bg-base);
  color: var(--text-muted);
  font-size: var(--fs-xxs);
}

.shortcut-actions { display: flex; flex-wrap: wrap; gap: 8px; }
.shortcut-editor { display: grid; gap: 10px; }
.shortcut-recorder {
  min-height: 64px;
  display: grid;
  place-items: center;
  padding: 10px;
  border: 1px dashed var(--line-strong);
  border-radius: var(--radius);
  outline: none;
  color: var(--text-muted);
  cursor: text;
}
.shortcut-recorder:focus { border-color: var(--accent); background: var(--accent-soft); color: var(--text); }

.setting-field {
  display: grid;
  gap: 7px;
  color: var(--text-muted);
  font-size: var(--fs-xs);
}

.setting-field :deep(.n-radio-group) { display: flex; }
.setting-field :deep(.n-radio-button) { flex: 1; text-align: center; }

.switch-row,
.output-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  color: var(--text-muted);
  font-size: var(--fs-xs);
}

.output-row .mono { color: var(--text); }
.output-value {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--text);
}

.saved-path {
  padding: 8px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  background: var(--bg-base);
  border: 1px solid var(--line);
  border-radius: var(--radius-sm);
  color: var(--text-muted);
  font-size: var(--fs-xxs);
}

@keyframes record-pulse {
  0%, 100% { opacity: 1; }
  50% { opacity: 0.35; }
}

@media (max-width: 820px) {
  .recording-body { grid-template-columns: 1fr; }
  .recording-settings { border-left: 0; border-top: 1px solid var(--line); }
  .preview-stage { min-height: 260px; }
  .recording-toolbar { align-items: flex-start; flex-direction: column; }
}
</style>
