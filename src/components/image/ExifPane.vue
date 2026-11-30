<script setup lang="ts">
import { ref } from 'vue';
import { NAlert, NButton, NInput, NInputGroup } from 'naive-ui';
import { host } from '@runtime-host';
import { takeGrant } from '../../frontend/uiLifecycle';
import type { PickedDirectory, PickedImageFile } from '../../frontend/host';
import Panel from '../ui/Panel.vue';

interface ExifField {
  tag: string;
  value: string;
}

const inputFile = ref<PickedImageFile | null>(null);
const outputDirectory = ref<PickedDirectory | null>(null);
const fields = ref<ExifField[]>([]);
const notice = ref('');
const success = ref('');
const loading = ref(false);
const stripping = ref(false);

async function pickFile() {
  notice.value = '';
  success.value = '';
  try {
    const [selected] = await host.pickFiles({ multiple: false });
    if (selected) {
      inputFile.value = selected;
      fields.value = [];
    }
  } catch (err) {
    notice.value = String(err);
  }
}

async function pickOutputDir() {
  try {
    outputDirectory.value = await host.pickDirectory();
  } catch (err) {
    notice.value = String(err);
  }
}

async function readExif() {
  if (!inputFile.value) {
    notice.value = '请先选择图片';
    return;
  }
  loading.value = true;
  notice.value = '';
  const input = takeGrant(inputFile)!;
  try {
    const result = await host.request<ExifField[]>('image.exif.read', {
      inputToken: input.token
    });
    fields.value = result;
    if (result.length === 0) {
      notice.value = '未找到 EXIF 信息（或图片不含 EXIF）';
    }
  } catch (err) {
    fields.value = [];
    notice.value = String(err);
  } finally {
    loading.value = false;
  }
}

async function stripExif() {
  notice.value = '';
  success.value = '';
  if (!inputFile.value) {
    notice.value = '请先选择图片';
    return;
  }
  if (!outputDirectory.value) {
    notice.value = '请选择输出目录';
    return;
  }
  stripping.value = true;
  const input = takeGrant(inputFile)!;
  const output = takeGrant(outputDirectory)!;
  try {
    const response = await host.request<{ outputName: string }>('image.exif.strip', {
      inputToken: input.token,
      outputToken: output.token
    });
    success.value = `已生成无 EXIF 副本：${response.outputName}`;
  } catch (err) {
    notice.value = String(err);
  } finally {
    stripping.value = false;
  }
}

</script>

<template>
  <div class="exif-pane">
    <Panel title="输入">
      <div class="form-row">
        <n-input-group>
          <n-input
            :value="inputFile?.name ?? ''"
            readonly
            placeholder="选择 JPEG 图片以查看 EXIF"
          />
          <n-button secondary @click="pickFile">选择图片</n-button>
          <n-button secondary :loading="loading" :disabled="!inputFile || loading || stripping" @click="readExif">读取</n-button>
        </n-input-group>
      </div>
    </Panel>

    <Panel title="EXIF 字段">
      <template #right>
        <span class="mono">{{ fields.length }} 项</span>
      </template>
      <div v-if="fields.length === 0" class="empty">
        {{ inputFile ? '尚未读取 EXIF 或此图不含 EXIF' : '还没有选择图片' }}
      </div>
      <table v-else class="exif-table">
        <thead>
          <tr>
            <th>字段</th>
            <th>值</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="field in fields" :key="field.tag">
            <td class="tag">{{ field.tag }}</td>
            <td class="value">{{ field.value }}</td>
          </tr>
        </tbody>
      </table>
    </Panel>

    <Panel title="清除 EXIF">
      <div class="form">
        <p class="note">
          目前仅支持 JPEG 清除。PNG / WebP 可先到"格式转换" tab 转成 JPEG 再回来清。
          清除会生成新副本，原图不动。
        </p>
        <label class="field">
          <span class="lbl">输出目录</span>
          <n-input-group>
            <n-input :value="outputDirectory?.name ?? ''" readonly placeholder="选择输出目录" />
            <n-button secondary @click="pickOutputDir">选择</n-button>
          </n-input-group>
        </label>

        <n-alert v-if="notice" type="error" :bordered="false">{{ notice }}</n-alert>
        <n-alert v-if="success" type="success" :bordered="false">{{ success }}</n-alert>

        <n-button
          type="primary"
          block
          :loading="stripping"
          :disabled="!inputFile || !outputDirectory"
          @click="stripExif"
        >
          {{ stripping ? '清除中...' : '生成无 EXIF 副本' }}
        </n-button>
      </div>
    </Panel>
  </div>
</template>

<style scoped>
.exif-pane {
  display: grid;
  gap: 16px;
  padding: 16px;
  height: 100%;
  overflow: auto;
}
.form-row { display: grid; gap: 8px; }
.form { display: grid; gap: 12px; }
.field { display: grid; gap: 6px; }
.lbl { font-size: var(--fs-xxs); color: var(--text-muted); }
.note {
  margin: 0;
  color: var(--text-muted);
  font-size: var(--fs-xs);
  line-height: 1.6;
}
.empty {
  padding: 40px 16px;
  text-align: center;
  color: var(--text-muted);
  border: 1px dashed var(--line-strong);
  border-radius: var(--radius-md);
  font-size: var(--fs-sm);
}
.exif-table {
  width: 100%;
  border-collapse: collapse;
  font-size: var(--fs-sm);
}
.exif-table thead th {
  text-align: left;
  color: var(--text-muted);
  font-size: var(--fs-xxs);
  font-weight: 500;
  padding: 6px 10px;
  border-bottom: 1px solid var(--line);
}
.exif-table tbody td {
  padding: 6px 10px;
  border-bottom: 1px solid var(--line-weak, var(--line));
  vertical-align: top;
}
.tag { color: var(--text-muted); width: 40%; }
.value {
  font-family: var(--font-mono, monospace);
  font-size: var(--fs-xs);
  word-break: break-all;
}
.mono { font-family: var(--font-mono, monospace); font-size: var(--fs-xs); }
</style>
