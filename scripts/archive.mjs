import { deflateRawSync, inflateRawSync } from 'node:zlib';

export const MAX_PACKAGE_BYTES = 256 * 1024 * 1024;
export const MAX_TOTAL_BYTES = 384 * 1024 * 1024;
export const MAX_FILE_BYTES = 128 * 1024 * 1024;
const MAX_ENTRIES = 4096;

export function safePath(name) {
  return typeof name === 'string' && name.length > 0 && name.length <= 240
    && !/[\\:\x00-\x1f\x7f]/.test(name)
    && !name.split('/').some(part => !part || part === '.' || part === '..' || /[. ]$/.test(part) || /^(?:con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\.|$)/i.test(part));
}

export function readArchive(buffer, { fileLimit = () => MAX_FILE_BYTES } = {}) {
  if (buffer.length > MAX_PACKAGE_BYTES || buffer.length < 22) throw new Error('Package size is invalid or too large');
  const end = buffer.length - 22;
  if (buffer.readUInt32LE(end) !== 0x06054b50 || buffer.readUInt16LE(end + 20) !== 0
    || buffer.readUInt32LE(end + 4) !== 0) throw new Error('Unsupported ZIP layout');
  const count = buffer.readUInt16LE(end + 10);
  let cursor = buffer.readUInt32LE(end + 16);
  if (count > MAX_ENTRIES || buffer.readUInt16LE(end + 8) !== count
    || cursor + buffer.readUInt32LE(end + 12) !== end) throw new Error('Unsupported ZIP size or entry count');
  const records = [], names = new Set(); let total = 0, localEnd = 0;
  for (let i = 0; i < count; i++) {
    if (cursor + 46 > end || buffer.readUInt32LE(cursor) !== 0x02014b50) throw new Error('Invalid ZIP central entry');
    const flags = buffer.readUInt16LE(cursor + 8), method = buffer.readUInt16LE(cursor + 10);
    const crc = buffer.readUInt32LE(cursor + 16), compressed = buffer.readUInt32LE(cursor + 20), size = buffer.readUInt32LE(cursor + 24);
    const nameLength = buffer.readUInt16LE(cursor + 28), extra = buffer.readUInt16LE(cursor + 30), comment = buffer.readUInt16LE(cursor + 32);
    const offset = buffer.readUInt32LE(cursor + 42), mode = buffer.readUInt32LE(cursor + 38) >>> 16;
    if (cursor + 46 + nameLength + extra + comment > end) throw new Error('Invalid ZIP entry size');
    const nameBytes = buffer.subarray(cursor + 46, cursor + 46 + nameLength), name = nameBytes.toString('utf8');
    if (!safePath(name) || !Buffer.from(name).equals(nameBytes)) throw new Error('Package contains an unsafe path');
    if (names.has(name) || [...names].some(previous => previous.toLowerCase() === name.toLowerCase())) throw new Error('Package contains duplicate entries');
    names.add(name);
    if (size > Math.min(MAX_FILE_BYTES, fileLimit(name)) || compressed > MAX_PACKAGE_BYTES || (total += size) > MAX_TOTAL_BYTES) throw new Error('Package entry size is too large');
    if ((flags & ~0x800) !== 0 || ![0, 8].includes(method) || extra || comment || buffer.readUInt16LE(cursor + 34)
      || (mode & 0xf000) !== 0x8000) throw new Error('Package entries must be regular unencrypted files');
    if (offset !== localEnd || offset + 30 > buffer.readUInt32LE(end + 16) || buffer.readUInt32LE(offset) !== 0x04034b50) throw new Error('Invalid ZIP local layout');
    const localName = buffer.readUInt16LE(offset + 26), localExtra = buffer.readUInt16LE(offset + 28), start = offset + 30 + localName + localExtra;
    if (localExtra || localName !== nameLength || !buffer.subarray(offset + 30, start).equals(nameBytes)
      || buffer.readUInt16LE(offset + 6) !== flags || buffer.readUInt16LE(offset + 8) !== method
      || buffer.readUInt32LE(offset + 14) !== crc || buffer.readUInt32LE(offset + 18) !== compressed
      || buffer.readUInt32LE(offset + 22) !== size || start + compressed > buffer.readUInt32LE(end + 16)) throw new Error('ZIP local entry does not match central entry');
    records.push({ name, method, crc, size, start, compressed }); localEnd = start + compressed;
    cursor += 46 + nameLength + extra + comment;
  }
  if (cursor !== end || localEnd !== buffer.readUInt32LE(end + 16)) throw new Error('Unexpected ZIP payload');
  const entries = new Map();
  for (const record of records) {
    const compressed = buffer.subarray(record.start, record.start + record.compressed);
    let content = compressed;
    if (record.method === 8) {
      const result = inflateRawSync(compressed, { info: true, maxOutputLength: Math.max(record.size, 1) });
      if (result.engine.bytesWritten !== compressed.length) throw new Error('Trailing bytes in compressed DEFLATE entry');
      content = result.buffer;
    }
    if (content.length !== record.size || crc32(content) !== record.crc) throw new Error('ZIP size or checksum mismatch');
    entries.set(record.name, content);
  }
  return entries;
}

export function writeArchive(entries) {
  const local = [], central = []; let offset = 0, count = 0, total = 0;
  for (const [name, content] of entries) {
    const filename = Buffer.from(name), bytes = Buffer.from(content);
    assertPackageBudget(count + 1, total += bytes.length);
    if (bytes.length > MAX_FILE_BYTES) throw new Error('Package file size is too large');
    const compressed = deflateRawSync(bytes), crc = crc32(bytes);
    const header = Buffer.alloc(30); header.writeUInt32LE(0x04034b50); header.writeUInt16LE(20, 4); header.writeUInt16LE(0x800, 6); header.writeUInt16LE(8, 8); header.writeUInt16LE(0x21, 12);
    header.writeUInt32LE(crc, 14); header.writeUInt32LE(compressed.length, 18); header.writeUInt32LE(bytes.length, 22); header.writeUInt16LE(filename.length, 26);
    const record = Buffer.alloc(46); record.writeUInt32LE(0x02014b50); record.writeUInt16LE(0x314, 4); record.writeUInt16LE(20, 6); record.writeUInt16LE(0x800, 8); record.writeUInt16LE(8, 10); record.writeUInt16LE(0x21, 14);
    record.writeUInt32LE(crc, 16); record.writeUInt32LE(compressed.length, 20); record.writeUInt32LE(bytes.length, 24); record.writeUInt16LE(filename.length, 28);
    record.writeUInt32LE(((name.startsWith('native/') || name.endsWith('/tesseract') || name.endsWith('.exe') ? 0o100755 : 0o100644) * 65536) >>> 0, 38); record.writeUInt32LE(offset, 42);
    local.push(header, filename, compressed); central.push(record, filename); offset += header.length + filename.length + compressed.length; count++;
  }
  const directory = Buffer.concat(central), end = Buffer.alloc(22); end.writeUInt32LE(0x06054b50); end.writeUInt16LE(count, 8); end.writeUInt16LE(count, 10); end.writeUInt32LE(directory.length, 12); end.writeUInt32LE(offset, 16);
  return Buffer.concat([...local, directory, end]);
}
function crc32(bytes) {
  let crc = 0xffffffff;
  for (const byte of bytes) { crc ^= byte; for (let i = 0; i < 8; i++) crc = (crc >>> 1) ^ (0xedb88320 & -(crc & 1)); }
  return (crc ^ 0xffffffff) >>> 0;
}

export function assertPackageBudget(fileCount, totalBytes) {
  if (!Number.isSafeInteger(fileCount) || fileCount < 0 || fileCount > MAX_ENTRIES) throw new Error('Package entry count is too large');
  if (!Number.isSafeInteger(totalBytes) || totalBytes < 0 || totalBytes > MAX_TOTAL_BYTES) throw new Error('Package payload size is too large');
}
