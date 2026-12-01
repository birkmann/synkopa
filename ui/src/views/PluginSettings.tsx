import { createMemo, For, Show } from 'solid-js';
import { be } from '../api/backend';
import { PLUGIN_FORMAT_LABEL, type PluginFolders, type PluginInfo } from '../api/types';
import { t } from '../lib/i18n';
import { createSignal, onCleanup, onMount } from '../lib/reactive';
import { pluginScan, requestPluginScan } from '../state/pluginScan';
import { FXMETA, Icon } from '../ui/icons';
import { InstIcon } from '../ui/instIcons';

const thumbs = new WeakMap<PluginInfo, Promise<string | null>>();
const effectIcons = { eq: FXMETA.eq, dynamics: FXMETA.comp, delay: FXMETA.delay, reverb: FXMETA.reverb,
  distortion: FXMETA.sat, filter: FXMETA.filter, modulation: FXMETA.chorus } as const;

function PluginArt(p: { item: PluginInfo; instrument: boolean }) {
  const [image, setImage] = createSignal<string | null>(null);
  const category = () => p.item.category.toLowerCase().split('|');
  const effect = () => Object.entries(effectIcons).find(([key]) => category().includes(key))?.[1] ?? FXMETA.plugin;
  let tile!: HTMLSpanElement;
  onMount(() => {
    if (p.item.format !== 'vst3' || typeof IntersectionObserver === 'undefined') return;
    let active = true;
    const obs = new IntersectionObserver(entries => {
      if (!entries.some(entry => entry.isIntersecting)) return;
      obs.disconnect();
      const request = thumbs.get(p.item) ?? be().pluginThumbnail(p.item.path, p.item.cid).catch(() => null);
      thumbs.set(p.item, request);
      void request.then(src => { if (active) setImage(src); });
    }, { root: tile.closest('.setpane') });
    obs.observe(tile);
    onCleanup(() => { active = false; obs.disconnect(); });
  });
  return <span ref={tile} class="plugin-art" aria-hidden="true" style={{ color: p.instrument ? 'var(--blue-hi)' : effect().color }}>
    <Show when={image()} fallback={<Show when={p.instrument} fallback={<Icon d={effect().icon} size={22} />}>
      <InstIcon id={category().includes('sampler') ? 'sample' : 'synth'} size={21} />
    </Show>}>{src => <img src={src()} alt="" onError={() => setImage(null)} />}</Show>
  </span>;
}

function PluginGroup(p: { title: string; destination: string; instrument?: boolean; items: PluginInfo[] }) {
  return <Show when={p.items.length}>
    <h3 class="sechd plugin-heading">{p.title} <small>{p.items.length}</small><span>{p.destination}</span></h3>
    <ul class="plugin-inventory plugin-results"><For each={p.items}>{item => <li>
      <PluginArt item={item} instrument={!!p.instrument} />
      <div class="plugin-name"><span>{item.name}</span><small>{item.vendor}</small>
        <Show when={item.unsupported}><small class="warn">{item.unsupported}</small></Show>
      </div><span class="plugin-format">{PLUGIN_FORMAT_LABEL[item.format]}</span>
    </li>}</For></ul>
  </Show>;
}

export function PluginSettings() {
  const [query, setQuery] = createSignal('');
  const matching = (items: PluginInfo[]) => {
    const term = query().trim().toLowerCase();
    return items.filter(p => [p.name, p.vendor, p.format, p.category].some(v => v.toLowerCase().includes(term)))
      .sort((a, b) => a.name.localeCompare(b.name) || a.vendor.localeCompare(b.vendor));
  };
  const instruments = createMemo(() => matching(pluginScan()?.instruments ?? []));
  const effects = createMemo(() => matching(pluginScan()?.plugins ?? []));
  const [folders, setFolders] = createSignal<PluginFolders | null>(null);
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal('');
  const run = async (action: () => Promise<void>) => {
    if (busy()) return;
    setBusy(true); setError('');
    try { await action(); } catch (e) { setError(String(e)); } finally { setBusy(false); }
  };
  const load = () => run(async () => {
    const f = await be().pluginSearchFolders();
    setFolders(f);
    if (f.supported) await requestPluginScan(false);
  });
  const edit = (remove?: string) => run(async () => {
    const path = remove ?? await be().pickFolder();
    if (!path) return;
    setFolders(await be().pluginSearchFolders(path, remove != null));
    await requestPluginScan(true, true);
  });
  onMount(() => { void load(); });
  return <>
    <Show when={error()}><p class="note err" role="alert">{error()}</p></Show>
    <Show when={folders()} fallback={
      <Show when={error()} fallback={<span class="note">{t('d.set.loading')}</span>}>
        <button class="smallbtn" onClick={load}>{t('d.ps.retry')}</button>
      </Show>
    }>{f => <Show when={f().supported} fallback={<p class="note">{t('d.ps.unsupported')}</p>}>
      <div class="plugin-scan-actions">
        <label class="plugin-search"><Icon d="M16 16l5 5 M18 10a8 8 0 1 1-16 0 8 8 0 0 1 16 0z" size={15} />
          <input type="search" aria-label={t('d.ps.search')} placeholder={t('d.ps.search')} value={query()} onInput={e => setQuery(e.currentTarget.value)} />
        </label>
        <button class="smallbtn" aria-label={t('d.ps.find')} disabled={busy()} onClick={() => run(async () => { await requestPluginScan(true); })}>
          <Icon d="M20 5v5h-5 M20 10a8 8 0 1 0-1 7" size={14} />{busy() ? t('d.set.scanning') : t('d.ps.find')}
        </button>
      </div>
      <details class="plugin-folders"><summary>{t('d.ps.folders')}</summary>
        <ul class="plugin-inventory"><For each={f().standard}>{path => <li>{path}</li>}</For>
          <For each={f().custom}>{path => <li><span>{path}</span><button class="smallbtn" disabled={busy()} aria-label={t('d.ps.remove') + ': ' + path} onClick={() => edit(path)}>{t('d.ps.remove')}</button></li>}</For>
        </ul>
        <button class="smallbtn" disabled={busy()} onClick={() => edit()}>{t('d.ps.add')}</button>
      </details>
      <Show when={pluginScan()}>{s => <>
        <For each={Object.entries(s().unavailable)}>{entry => <p class="note warn">{entry[0].toUpperCase()} · {entry[1]}</p>}</For>
        <Show when={!error() && !busy() && !s().plugins.length && !s().instruments?.length}><p class="note">{t('d.ps.empty')}</p></Show>
        <Show when={query().trim() && !instruments().length && !effects().length && (s().plugins.length || s().instruments?.length)}><p class="note" role="status">{t('d.ps.noMatch')}</p></Show>
        <PluginGroup instrument destination={t('d.ps.rack')} title={t('d.ps.instruments')} items={instruments()} />
        <PluginGroup destination={t('d.ps.mixer')} title={t('d.ps.effects')} items={effects()} />
      </>}</Show>
    </Show>}</Show>
  </>;
}
