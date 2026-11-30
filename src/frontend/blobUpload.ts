import type { ImageHost, ImageMime } from './host';

export interface UploadedImageResource {
  resourceId: string;
  resourceUrl?: string;
  name?: string;
  byteLength?: number;
}

const DEFAULT_CHUNK_BYTES = 512 * 1024;

export async function uploadBlob(
  imageHost: ImageHost,
  blob: Blob,
  mime: ImageMime,
  chunkBytes = DEFAULT_CHUNK_BYTES
): Promise<UploadedImageResource> {
  if (!Number.isSafeInteger(chunkBytes) || chunkBytes <= 0 || chunkBytes > 1024 * 1024) {
    throw new Error('IMAGE_BLOB_CHUNK_SIZE_INVALID');
  }
  if (blob.size === 0 || blob.size > 50 * 1024 * 1024) throw new Error('IMAGE_BLOB_SIZE_INVALID');

  const bytes = new Uint8Array(await blob.arrayBuffer());
  const opened = await imageHost.request<{ sessionId: string }>('image.blob.begin', {
    mime,
    byteLength: bytes.byteLength
  });

  try {
    for (let offset = 0, sequence = 0; offset < bytes.byteLength; offset += chunkBytes, sequence += 1) {
      const chunk = bytes.subarray(offset, Math.min(offset + chunkBytes, bytes.byteLength));
      await imageHost.request('image.blob.append', {
        sessionId: opened.sessionId,
        sequence,
        base64: bytesToBase64(chunk)
      });
    }

    const digest = await crypto.subtle.digest('SHA-256', bytes);
    return await imageHost.request<UploadedImageResource>('image.blob.finish', {
      sessionId: opened.sessionId,
      byteLength: bytes.byteLength,
      sha256: bytesToHex(new Uint8Array(digest))
    });
  } catch (error) {
    await imageHost.request('image.blob.cancel', { sessionId: opened.sessionId }).catch(() => {});
    throw error;
  }
}

function bytesToBase64(bytes: Uint8Array): string {
  let binary = '';
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary);
}

function bytesToHex(bytes: Uint8Array): string {
  return [...bytes].map((byte) => byte.toString(16).padStart(2, '0')).join('');
}
