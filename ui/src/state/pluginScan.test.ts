import { expect, it, vi } from 'vitest';
import type { PluginScan } from '../api/types';

const { scan } = vi.hoisted(() => ({ scan: vi.fn() }));
vi.mock('../api/backend', () => ({ be: () => ({ pluginScan: scan }) }));
vi.mock('./ui', () => ({ say: vi.fn() }));
import { pluginScan, requestPluginScan } from './pluginScan';

it('queues a real scan after a cached read, coalesces requests and retains the list on failure', async () => {
  const cached: PluginScan = { plugins: [], unavailable: {} };
  const fresh: PluginScan = { ...cached, instruments: [] };
  let release!: (s: PluginScan) => void;
  scan.mockImplementationOnce(() => new Promise<PluginScan>(resolve => { release = resolve; })).mockResolvedValueOnce(fresh);
  const read = requestPluginScan(false);
  const scanA = requestPluginScan(true);
  const scanB = requestPluginScan(true);
  release(cached);
  await Promise.all([read, scanA, scanB]);
  expect(scan.mock.calls).toEqual([[false], [true]]);
  expect(pluginScan()).toBe(fresh);
  scan.mockRejectedValueOnce(new Error('worker unavailable'));
  await expect(requestPluginScan(true)).rejects.toThrow('worker unavailable');
  expect(pluginScan()).toBe(fresh);
});

it('scans changed folders even when a full scan is already running', async () => {
  scan.mockClear();
  const result = { plugins: [], unavailable: {} };
  let release!: (s: PluginScan) => void;
  scan.mockImplementationOnce(() => new Promise<PluginScan>(resolve => { release = resolve; })).mockResolvedValueOnce(result);
  const first = requestPluginScan(true);
  const second = requestPluginScan(true, true);
  release(result);
  await Promise.all([first, second]);
  expect(scan.mock.calls).toEqual([[true], [true]]);
});
