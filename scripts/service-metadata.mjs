const HEADER = Buffer.from('\0ATIMAGE_SERVICE_METADATA_V1\0');
const FOOTER = Buffer.from('\0ATIMAGE_SERVICE_METADATA_END\0');

export function assertServiceMetadata(bytes, { version, targetTriple }) {
  const invalid = () => { throw new Error('Native service metadata identity, exact version, or target mismatch'); };
  const offset = bytes.indexOf(HEADER);
  if (offset < 0 || bytes.indexOf(HEADER, offset + HEADER.length) !== -1 || offset + HEADER.length + 4 > bytes.length) invalid();
  const start = offset + HEADER.length + 4, length = bytes.readUInt32LE(start - 4), end = start + length;
  const metadata = { schemaVersion: 1, appId: 'com.attson.image', service: 'atimage-service', version, target: targetTriple };
  const expected = Buffer.from(JSON.stringify(metadata));
  if (length !== expected.length || end + FOOTER.length > bytes.length || !bytes.subarray(start, end).equals(expected)
    || bytes.indexOf(FOOTER) !== end || bytes.indexOf(FOOTER, end + FOOTER.length) !== -1) invalid();
  return metadata;
}
