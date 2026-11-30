import type { ImageHost } from './host';
import type { RecordingProfile } from '../components/recording/recording';
import { StreamingSha256 } from './sha256';

export function createRecordingUpload(host: ImageHost, profile: RecordingProfile, options: { chunkBytes?: number; maxPendingBytes?: number } = {}) {
  const chunkBytes = options.chunkBytes ?? 512 * 1024;
  const maxPendingBytes = options.maxPendingBytes ?? 8 * 1024 * 1024;
  if (!Number.isSafeInteger(chunkBytes) || chunkBytes < 1 || chunkBytes > 1024 * 1024 || !Number.isSafeInteger(maxPendingBytes) || maxPendingBytes < 1) throw new Error('IMAGE_RECORDING_LIMIT_INVALID');
  let sessionId = '', ended = false, finishing = false, sequence = 0, byteLength = 0, pending = 0;
  let queue: Promise<void> = Promise.resolve();
  let failure: unknown;
  const hash = new StreamingSha256();
  const sessionEnded = () => new Error('IMAGE_RECORDING_SESSION_ENDED');
  async function cancel() {
    ended = true;
    const current = sessionId; sessionId = '';
    if (current) await host.request('image.recording.file.cancel', { sessionId: current }).catch(() => {});
  }
  return {
    async begin() {
      if (ended || sessionId) throw sessionEnded();
      const opened = await host.request<{ sessionId: string }>('image.recording.file.begin', { mime: profile.mimeType, extension: profile.extension });
      sessionId = opened.sessionId;
      if (ended) { await cancel(); throw sessionEnded(); }
    },
    append(blob: Blob): Promise<void> {
      if (ended || finishing || !sessionId) return Promise.reject(sessionEnded());
      if (pending + blob.size > maxPendingBytes || byteLength + pending + blob.size > 4 * 1024 ** 3) {
        failure = new Error('IMAGE_RECORDING_BUFFER_FULL');
        return cancel().then(() => { throw failure; });
      }
      pending += blob.size;
      const operation = queue.then(async () => {
        if (ended) throw sessionEnded();
        for (let offset = 0; offset < blob.size; offset += chunkBytes) {
          const bytes = new Uint8Array(await blob.slice(offset, offset + chunkBytes).arrayBuffer());
          if (ended) throw sessionEnded();
          let binary = ''; for (const byte of bytes) binary += String.fromCharCode(byte);
          await host.request('image.recording.file.append', { sessionId, sequence, base64: btoa(binary) });
          hash.update(bytes); byteLength += bytes.length; sequence++;
        }
      }).catch(async (error) => { failure = error; await cancel(); throw error; }).finally(() => { pending -= blob.size; });
      queue = operation.catch(() => {});
      return operation;
    },
    async finish<T>() {
      if (ended || finishing || !sessionId) throw sessionEnded();
      finishing = true;
      await queue;
      if (failure) throw failure;
      if (ended) throw sessionEnded();
      if (!byteLength) { await cancel(); throw new Error('IMAGE_RECORDING_EMPTY'); }
      const current = sessionId;
      try {
        const result = await host.request<T>('image.recording.file.finish', { sessionId: current, extension: profile.extension, byteLength, sha256: hash.hex() });
        ended = true; sessionId = '';
        return result;
      } catch (error) { await cancel(); throw error; }
    },
    cancel
  };
}
