// @ts-nocheck
import { describe, expect, it } from 'vitest';
import { assertReleaseAssetSet, expectedReleaseAssets, assertVersionAlignment, verificationIdentity } from '../scripts/verify-release.mjs';

describe('Image release assets', () => {
  const expected = ['AT.Image_0.1.0_linux_aarch64.atpkg', 'AT.Image_0.1.0_linux_aarch64.deb', 'AT.Image_0.1.0_linux_x86_64.atpkg', 'AT.Image_0.1.0_linux_x86_64.deb', 'AT.Image_0.1.0_macos_aarch64.atpkg', 'AT.Image_0.1.0_macos_aarch64.dmg', 'AT.Image_0.1.0_macos_x86_64.atpkg', 'AT.Image_0.1.0_macos_x86_64.dmg', 'AT.Image_0.1.0_windows_x86_64.atpkg', 'AT.Image_0.1.0_windows_x86_64.exe'];
  it('requires exactly ten nonempty regular files', () => {
    expect(expectedReleaseAssets('0.1.0')).toEqual(expected);
    const entries = expected.map(name => ({ name, isFile: true, size: 1 }));
    expect(() => assertReleaseAssetSet(entries, '0.1.0')).not.toThrow();
    for (const bad of [entries.slice(1), [...entries, entries[0]], [...entries, { name: 'SHA256SUMS', isFile: true, size: 1 }], entries.map((e, i) => i ? e : { ...e, size: 0 }), entries.map((e, i) => i ? e : { ...e, isFile: false })]) expect(() => assertReleaseAssetSet(bad, '0.1.0')).toThrow();
  });
  it('checks all four version locations and rejects malformed tags', () => {
    const versions = { tagName: 'v0.1.0-alpha.0', packageVersion: '0.1.0-alpha.0', tauriVersion: '0.1.0-alpha.0', serviceCargoVersion: '0.1.0-alpha.0', tauriCargoVersion: '0.1.0-alpha.0' };
    expect(assertVersionAlignment(versions)).toBe('0.1.0-alpha.0');
    for (const field of ['packageVersion', 'tauriVersion', 'serviceCargoVersion', 'tauriCargoVersion', 'tagName']) expect(() => assertVersionAlignment({ ...versions, [field]: 'wrong' })).toThrow();
  });
  it('never silently uses test verification identity in production', () => {
    expect(() => verificationIdentity({})).toThrow(/required/);
    expect(verificationIdentity({}, { testSigning: true }).keyId).toBe('attson-image-test');
  });
});
