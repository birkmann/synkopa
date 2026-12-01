// The installed plugins, scanned once per session and shared by the FX picker (effects) and the
// Channel Rack's instrument menus (VST3 instruments). A rescan opens only modules it has not seen.
import { createSignal } from '../lib/reactive';
import { be } from '../api/backend';
import type { PluginScan } from '../api/types';
import { say } from './ui';

const [scan, setScan] = createSignal<PluginScan | null>(null);
let scanning: Promise<PluginScan> | null = null;

/** The last scan, or null while none has finished. */
export const pluginScan = scan;

let probing = false;
export function requestPluginScan(rescan: boolean, foldersChanged = false): Promise<PluginScan> {
  if (scanning) {
    if (!rescan || (probing && !foldersChanged)) return scanning;
    return scanning.catch(() => undefined).then(() => requestPluginScan(true));
  }
  const previous = scan();
  probing = rescan;
  if (rescan) setScan(null);
  scanning = be().pluginScan(rescan).then(r => { setScan(r); return r; })
    .catch(e => { setScan(previous); throw e; })
    .finally(() => { scanning = null; });
  return scanning;
}

/** Legacy menus report failures through the status bar and stay usable for a retry. */
export function runPluginScan(rescan: boolean): Promise<PluginScan> {
  return requestPluginScan(rescan).catch(e => {
    say(String(e));
    const fallback = scan() ?? { plugins: [], instruments: [], unavailable: {} };
    setScan(fallback);
    return fallback;
  });
}

export const ensurePluginScan = () => { if (!scan()) void runPluginScan(false); };
