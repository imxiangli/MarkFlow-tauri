// Startup open-path contract: CLI paths ride in InitialState.openPaths (not only mf:open-paths).
import { test } from 'node:test'
import assert from 'node:assert/strict'
import type { InitialState } from '../src/shared/types.ts'

test('InitialState includes openPaths array for bootstrap', () => {
  const init = {
    settings: {} as InitialState['settings'],
    recent: [],
    session: null,
    locale: 'en-US',
    platform: 'darwin',
    version: '0',
    homeDir: '/',
    isFirstWindow: true,
    isPackaged: true,
    backups: [],
    openPaths: ['/tmp/cli.md']
  } satisfies InitialState
  assert.deepEqual(init.openPaths, ['/tmp/cli.md'])
})