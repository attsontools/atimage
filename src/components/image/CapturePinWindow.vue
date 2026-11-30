<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue';
import { host } from '@runtime-host';
import { createResourceSlot, pinSize } from '../../frontend/uiLifecycle';

const resourceId = ref('');
const resourceUrl = ref('');
const menuOpen = ref(false);
const menuPos = ref({ x: 0, y: 0 });
let removeEvents: (() => void) | null = null;
const resource = createResourceSlot();
let disposed = false;
let naturalWidth = 1, naturalHeight = 1, zoom = 1;
let resizeRevision = 0;

async function resize(zoomFactor: number) {
  const size = pinSize(naturalWidth, naturalHeight, zoomFactor);
  const revision = ++resizeRevision;
  zoom = size.width / naturalWidth;
  await host.resizeWindow(size).catch((error) => console.warn('[pin] resize failed', error));
  if (revision !== resizeRevision || disposed) return;
}

function onImageLoad(event: Event) {
  const image = event.target as HTMLImageElement;
  naturalWidth = image.naturalWidth;
  naturalHeight = image.naturalHeight;
  void resize(Math.min(1, 800 / naturalWidth, 600 / naturalHeight));
}

function onWheel(event: WheelEvent) {
  if (!resourceId.value) return;
  void resize(zoom * (event.deltaY < 0 ? 1.1 : 1 / 1.1));
}

const imageSrc = computed(() => resourceUrl.value);

function onKeydown(event: KeyboardEvent) {
  if (event.key === 'Escape') {
    close();
  }
}

async function close() {
  disposed = true;
  resizeRevision++;
  resource.clear();
  resourceId.value = ''; resourceUrl.value = '';
  try {
    await host.closeWindow();
  } catch (err) {
    console.error('[pin] close failed', err);
  }
}

function openMenu(event: MouseEvent) {
  event.preventDefault();
  menuPos.value = { x: event.clientX, y: event.clientY };
  menuOpen.value = true;
}

function closeMenu() {
  menuOpen.value = false;
}

async function copyToClipboard() {
  closeMenu();
  if (!resourceId.value) return;
  await host.request('image.clipboard.copy', { resourceId: resourceId.value }).catch((err) => {
    console.warn('[pin] copy failed', err);
  });
}

async function saveAs() {
  closeMenu();
  if (!resourceId.value) return;
  const ts = new Date().toISOString().replace(/[:.]/g, '-');
  const target = await host.pickSavePath({ suggestedName: `atimage-pin-${ts}.png` });
  if (!target) return;
  await host.request('image.output.write', {
    resourceId: resourceId.value,
    outputToken: target.token
  }).catch((err) => {
    console.warn('[pin] save-as failed', err);
  });
}

function startDrag(event: MouseEvent) {
  if (event.button === 0 && !menuOpen.value) void host.startWindowDrag();
}

onMounted(() => {
  removeEvents = host.onEvent((event) => {
    if (event.type === 'image.resource.release' && typeof event.resourceId === 'string') {
      resource.release(event.resourceId);
      if (event.resourceId === resourceId.value) void close();
      return;
    }
    if (event.type !== 'image.pin.activated') return;
    if (disposed || typeof event.resourceId !== 'string' || typeof event.resourceUrl !== 'string') return;
    if (!resource.replace({ resourceId: event.resourceId, resourceUrl: event.resourceUrl })) return;
    resourceId.value = event.resourceId;
    resourceUrl.value = event.resourceUrl;
  });
  window.addEventListener('keydown', onKeydown);
  window.addEventListener('click', closeMenu);
});

onUnmounted(() => {
  disposed = true;
  resizeRevision++;
  resource.clear();
  window.removeEventListener('keydown', onKeydown);
  window.removeEventListener('click', closeMenu);
  removeEvents?.();
  removeEvents = null;
  void host.closeWindow().catch(() => {});
});
</script>

<template>
  <div
    class="pin-root"
    @mousedown="startDrag"
    @contextmenu.prevent="openMenu"
    @dblclick="close"
    @wheel.prevent="onWheel"
  >
    <img
      v-if="imageSrc"
      :src="imageSrc"
      draggable="false"
      class="pin-image"
      @load="onImageLoad"
    />

    <div
      v-if="menuOpen"
      class="pin-menu"
      :style="{ left: menuPos.x + 'px', top: menuPos.y + 'px' }"
      @click.stop
    >
      <button @click="copyToClipboard">复制到剪贴板</button>
      <button @click="saveAs">另存为...</button>
      <button @click="resize(1)">原始尺寸</button>
      <div class="divider"></div>
      <button @click="close">关闭</button>
    </div>
  </div>
</template>

<style scoped>
.pin-root {
  position: fixed;
  inset: 0;
  overflow: hidden;
  background: transparent;
  cursor: grab;
  user-select: none;
}
.pin-root:active { cursor: grabbing; }
.pin-image {
  display: block;
  width: 100%;
  height: 100%;
  -webkit-user-drag: none;
  border-radius: var(--radius-sm);
  box-shadow: var(--shadow-pop);
  pointer-events: none;
}

.pin-menu {
  position: fixed;
  min-width: 160px;
  padding: 4px;
  background: var(--bg-overlay);
  border: 1px solid var(--line-strong);
  border-radius: var(--radius);
  box-shadow: var(--shadow-pop);
  z-index: 100;
  display: grid;
  gap: 2px;
}
.pin-menu button {
  padding: 6px 10px;
  border: none;
  background: transparent;
  color: var(--text);
  text-align: left;
  font-size: var(--fs-md);
  cursor: pointer;
  border-radius: var(--radius-sm);
}
.pin-menu button:hover { background: var(--bg-elev-2); }
.pin-menu .divider {
  height: 1px;
  background: var(--line-strong);
  margin: 4px 6px;
}
</style>
