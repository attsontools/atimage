import { execFileSync } from 'node:child_process';
import { chmod, copyFile, mkdir, readFile } from 'node:fs/promises';
import { homedir } from 'node:os';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { assertNativeTarget, boundedRead, resolveReleaseTarget } from './prepare-runtime.mjs';
import { assertServiceMetadata } from './service-metadata.mjs';

export function serviceBuildPlan({ root, targetTriple, release = false, env = process.env, homeDirectory = homedir() }) {
  const target = resolveReleaseTarget(targetTriple), extension = target.targetOs === 'windows' ? '.exe' : '';
  const args = ['build', '--locked', '--bin', 'atimage-service', '--target', targetTriple];
  const environment = { ...env };
  if (release) {
    args.push('--release');
    const flags = environment.CARGO_ENCODED_RUSTFLAGS ? environment.CARGO_ENCODED_RUSTFLAGS.split('\x1f').filter(Boolean) : (environment.RUSTFLAGS || '').split(/\s+/).filter(Boolean);
    const remap = `--remap-path-prefix=${homeDirectory}=/build`;
    if (!flags.includes(remap)) flags.push(remap);
    environment.CARGO_ENCODED_RUSTFLAGS = flags.join('\x1f'); delete environment.RUSTFLAGS;
  }
  return { args, env: environment,
    source: path.join(root, 'target', targetTriple, release ? 'release' : 'debug', `atimage-service${extension}`),
    destination: path.join(root, 'src-tauri/binaries', `atimage-service-${targetTriple}${extension}`) };
}
export async function stageService(options) {
  const plan = serviceBuildPlan(options);
  execFileSync('cargo', plan.args, { cwd: options.root, env: plan.env, stdio: 'inherit' });
  const bytes = await boundedRead(plan.source, 128 * 1024 * 1024);
  assertNativeTarget(bytes, resolveReleaseTarget(options.targetTriple));
  const { version } = JSON.parse(await readFile(path.join(options.root, 'package.json'), 'utf8'));
  assertServiceMetadata(bytes, { version, targetTriple: options.targetTriple });
  await mkdir(path.dirname(plan.destination), { recursive: true }); await copyFile(plan.source, plan.destination);
  if (!options.targetTriple.includes('windows')) await chmod(plan.destination, 0o755);
  return plan.destination;
}
export function rustHostTarget() {
  const target = execFileSync('rustc', ['-vV'], { encoding: 'utf8' }).match(/^host: (.+)$/m)?.[1];
  if (!target) throw new Error('Unable to determine Rust host target'); return target;
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) console.log(await stageService({ root: path.resolve(import.meta.dirname, '..'), targetTriple: process.env.ATIMAGE_RELEASE_TARGET || process.env.TAURI_ENV_TARGET_TRIPLE || rustHostTarget(), release: process.argv.includes('--release') }));
