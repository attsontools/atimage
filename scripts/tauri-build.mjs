import { spawnSync } from 'node:child_process';
import { createRequire } from 'node:module';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { resolveReleaseTarget, validateRuntime } from './prepare-runtime.mjs';
import { rustHostTarget, stageService } from './stage-service.mjs';

export async function tauriBuildConfig({ root, targetTriple }) {
  const target = resolveReleaseTarget(targetTriple);
  await validateRuntime(path.join(root, 'runtimes', targetTriple), target);
  return { bundle: { resources: { [`../runtimes/${targetTriple}/`]: 'runtime/' } } };
}
async function main() {
  const args = process.argv.slice(2).filter(value => value !== '--'), root = path.resolve(import.meta.dirname, '..');
  const targetIndex = args.indexOf('--target');
  const targetTriple = targetIndex >= 0 ? args[targetIndex + 1] : process.env.ATIMAGE_RELEASE_TARGET || rustHostTarget();
  const config = await tauriBuildConfig({ root, targetTriple });
  await stageService({ root, targetTriple, release: !args.includes('--debug') });
  if (targetIndex < 0) args.push('--target', targetTriple);
  const require = createRequire(import.meta.url);
  const result = spawnSync(process.execPath, [require.resolve('@tauri-apps/cli/tauri.js'), 'build', ...args, '--config', JSON.stringify(config)], { cwd: root, env: process.env, stdio: 'inherit' });
  if (result.error) throw result.error; process.exitCode = result.status ?? 1;
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) await main();
