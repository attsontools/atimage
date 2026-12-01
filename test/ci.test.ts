import { existsSync, readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';

const workflow = existsSync('.github/workflows/ci.yml')
  ? readFileSync('.github/workflows/ci.yml', 'utf8')
  : '';

function qualityJob() {
  return workflow.match(/^  quality:\n([\s\S]*?)(?=^  [a-z]+:|$(?![\s\S]))/m)?.[1] ?? '';
}

function commands() {
  return [...qualityJob().matchAll(/^      - run: (.+)$/gm)].map((match) => match[1]);
}

describe('pull request quality workflow', () => {
  it('runs one stable quality check for pull requests and pushes to main', () => {
    expect(workflow).toMatch(/on:\n  pull_request:\n    branches: \[main\]\n  push:\n    branches: \[main\]/);
    expect(workflow).toContain('permissions:\n  contents: read');
    expect(workflow).toContain('group: image-ci-${{ github.workflow }}-${{ github.ref }}');
    expect(qualityJob()).toMatch(/^    name: quality$/m);
    expect(qualityJob()).toMatch(/^    runs-on: ubuntu-24\.04$/m);
  });

  it('checks the complete frontend and native test boundary with locked dependencies', () => {
    expect(commands()).toEqual([
      'pnpm install --frozen-lockfile',
      'pnpm test',
      'pnpm build',
      'pnpm build:plugin',
      'cargo fmt --check --all',
      'cargo fmt --check --manifest-path src-tauri/Cargo.toml',
      'cargo test --locked',
      'pnpm stage:service --release',
      'cargo test --locked --manifest-path src-tauri/Cargo.toml'
    ]);
    expect(qualityJob()).toContain('node-version: 22');
    expect(qualityJob()).toContain('cache-dependency-path: pnpm-lock.yaml');
    expect(qualityJob()).toContain('libwebkit2gtk-4.1-dev');
    expect(qualityJob()).toContain('libpipewire-0.3-dev');
  });
});
