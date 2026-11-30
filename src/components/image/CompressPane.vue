<script setup lang="ts">
import { computed, ref } from 'vue';
import { NAlert, NButton, NInput, NInputGroup, NSlider } from 'naive-ui';
import { host } from '@runtime-host';
import { takeGrant } from '../../frontend/uiLifecycle';
import type { PickedDirectory, PickedImageFile } from '../../frontend/host';
import Panel from '../ui/Panel.vue';

interface CompressItemResult {
  inputToken: string;
  inputName: string;
  outputName: string;
  originalSize: number;
  compressedSize: number;
}

interface CompressFailure {
  inputToken: string;
  inputName: string;
  message: string;
}

interface CompressResponse {
  succeeded: CompressItemResult[];
  failed: CompressFailure[];
}

const inputFiles = ref<PickedImageFile[]>([]);
const outputDirectory = ref<PickedDirectory | null>(null);
const quality = ref(80);
const submitting = ref(false);
const notice = ref('');
const succeeded = ref<CompressItemResult[]>([]);
const failed = ref<CompressFailure[]>([]);

const totalOriginal = computed(() =>
  succeeded.value.reduce((sum, item) => sum + item.originalSize, 0)
);
const totalCompressed = computed(() =>
  succeeded.value.reduce((sum, item) => sum + item.compressedSize, 0)
);
const totalReductionPct = computed(() => {
  if (totalOriginal.value === 0) return 0;
  return Math.round(((totalOriginal.value - totalCompressed.value) / totalOriginal.value) * 100);
});

async function pickFiles() {
  notice.value = '';
  try {
    inputFiles.value = await host.pickFiles({ multiple: true });
  } catch (err) {
    notice.value = String(err);
  }
}

async function pickOutputDir() {
  notice.value = '';
  try {
    outputDirectory.value = await host.pickDirectory();
  } catch (err) {
    notice.value = String(err);
  }
}

function clearInputs() {
  inputFiles.value = [];
  succeeded.value = [];
  failed.value = [];
}

function removeInput(index: number) {
  inputFiles.value.splice(index, 1);
}

async function startCompress() {
  notice.value = '';
  succeeded.value = [];
  failed.value = [];

  if (inputFiles.value.length === 0) {
    notice.value = '请选择要压缩的图片';
    return;
  }
  if (!outputDirectory.value) {
    notice.value = '请选择输出目录';
    return;
  }

  submitting.value = true;
  const inputs = inputFiles.value;
  inputFiles.value = [];
  const output = takeGrant(outputDirectory)!;
  try {
    const response = await host.request<CompressResponse>('image.compress', {
      inputTokens: inputs.map((file) => file.token),
      outputToken: output.token,
      quality: quality.value
    });
    succeeded.value = response.succeeded;
    failed.value = response.failed;
  } catch (err) {
    notice.value = String(err);
  } finally {
    submitting.value = false;
  }
}

function formatSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

</script>

<template>
  <div class="compress-pane">
    <div class="grid">
      <Panel title="输入">
        <template #right>
          <span class="mono">{{ inputFiles.length }} 张</span>
        </template>
        <div class="input-actions">
          <n-button secondary @click="pickFiles">选择图片</n-button>
          <n-button secondary v-if="inputFiles.length > 0" @click="clearInputs">清空</n-button>
        </div>
        <div v-if="inputFiles.length === 0" class="empty">还没有选择图片</div>
        <ul v-else class="input-list">
          <li v-for="(file, idx) in inputFiles" :key="file.token" class="input-item">
            <span class="filename">{{ file.name }}</span>
            <button class="remove-btn" @click="removeInput(idx)">×</button>
          </li>
        </ul>
      </Panel>

      <Panel title="参数">
        <div class="form">
          <label class="field">
            <span class="lbl">质量（1-100，越低越小）</span>
            <div class="quality-row">
              <n-slider v-model:value="quality" :min="1" :max="100" style="flex: 1" />
              <span class="quality-value mono">{{ quality }}</span>
            </div>
          </label>

          <label class="field">
            <span class="lbl">输出目录</span>
            <n-input-group>
              <n-input :value="outputDirectory?.name ?? ''" readonly placeholder="选择输出目录" />
              <n-button secondary @click="pickOutputDir">选择</n-button>
            </n-input-group>
          </label>

          <n-alert v-if="notice" type="error" :bordered="false">{{ notice }}</n-alert>

          <n-button
            type="primary"
            block
            :loading="submitting"
            :disabled="inputFiles.length === 0 || !outputDirectory"
            @click="startCompress"
          >
            {{ submitting ? '压缩中...' : '开始压缩' }}
          </n-button>
        </div>
      </Panel>
    </div>

    <Panel v-if="succeeded.length > 0 || failed.length > 0" title="结果">
      <template #right>
        <span v-if="succeeded.length > 0" class="mono">
          总量 {{ formatSize(totalOriginal) }} → {{ formatSize(totalCompressed) }}
          <span class="tag-reduction">-{{ totalReductionPct }}%</span>
        </span>
      </template>
      <ul v-if="succeeded.length > 0" class="result-list">
        <li v-for="item in succeeded" :key="item.outputName" class="result-item">
          <span class="filename">{{ item.inputName }}</span>
          <span class="sizes mono">
            {{ formatSize(item.originalSize) }} → {{ formatSize(item.compressedSize) }}
            <span class="tag-reduction">
              -{{ Math.round(((item.originalSize - item.compressedSize) / item.originalSize) * 100) }}%
            </span>
          </span>
        </li>
      </ul>
      <ul v-if="failed.length > 0" class="result-list failed">
        <li v-for="item in failed" :key="item.inputToken" class="result-item">
          <span class="filename">{{ item.inputName }}</span>
          <span class="err">{{ item.message }}</span>
        </li>
      </ul>
    </Panel>
  </div>
</template>

<style scoped>
.compress-pane {
  display: grid;
  gap: 16px;
  padding: 16px;
  height: 100%;
  overflow: auto;
}
.grid {
  display: grid;
  grid-template-columns: 1.1fr 1fr;
  gap: 16px;
}
@media (max-width: 1100px) {
  .grid { grid-template-columns: 1fr; }
}
.input-actions {
  display: flex;
  gap: 8px;
  margin-bottom: 8px;
}
.input-list {
  list-style: none;
  padding: 0;
  margin: 0;
  display: grid;
  gap: 4px;
  max-height: 260px;
  overflow: auto;
}
.input-item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 6px 10px;
  background: var(--bg-elev);
  border-radius: var(--radius-sm);
  font-size: var(--fs-sm);
}
.filename {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  max-width: 320px;
}
.remove-btn {
  background: none;
  border: none;
  color: var(--text-muted);
  cursor: pointer;
  font-size: 16px;
  line-height: 1;
  padding: 0 4px;
}
.remove-btn:hover { color: var(--text); }
.form { display: grid; gap: 12px; }
.field { display: grid; gap: 6px; }
.lbl {
  font-size: var(--fs-xxs);
  color: var(--text-muted);
}
.quality-row {
  display: flex;
  align-items: center;
  gap: 12px;
}
.quality-value {
  min-width: 32px;
  text-align: right;
}
.empty {
  padding: 40px 16px;
  text-align: center;
  color: var(--text-muted);
  border: 1px dashed var(--line-strong);
  border-radius: var(--radius-md);
  font-size: var(--fs-sm);
}
.result-list {
  list-style: none;
  padding: 0;
  margin: 0;
  display: grid;
  gap: 4px;
}
.result-list.failed { margin-top: 8px; }
.result-item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 6px 10px;
  background: var(--bg-elev);
  border-radius: var(--radius-sm);
  font-size: var(--fs-sm);
}
.sizes {
  color: var(--text-muted);
  font-size: var(--fs-xs);
}
.tag-reduction {
  color: var(--accent);
  margin-left: 6px;
}
.err {
  color: var(--danger, #f87171);
  font-size: var(--fs-xs);
}
.mono {
  font-family: var(--font-mono, monospace);
  font-size: var(--fs-xs);
}
</style>
