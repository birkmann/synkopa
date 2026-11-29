import { For, Show } from 'solid-js';
import type { JSX } from '@solidjs/web';
import { createSignal } from '../lib/reactive';
import { clamp } from '../lib/format';
import { t } from '../lib/i18n';
import { dblCheck, fineMul, KNOB_TRAVEL, knobDrag, track } from './drag';

export interface KnobProps {
  /** Normalised position 0..1. */
  t: () => number;
  /** Where the value arc starts (0 = left end, 0.5 = centre for bipolar params). */
  zero?: () => number;
  text: () => string;
  label: string;
  title?: string;
  key: string;
  onStart: () => void;
  onChange: (t: number) => void;
  onEnd: () => void;
  onReset: () => void;
  /** Wheel: a step of ±0.02 (fine: ±0.004) in normalised units. */
  onWheel: (t: number) => void;
  /** Right-click (automation / reset menu). */
  onMenu?: (x: number, y: number) => void;
  /** Labels under the two ends of the travel (e.g. "robot" / "natural"). */
  ends?: [string, string];
  /** Automated by a playlist clip: shows a marker; `t`/`text` then show the automated value. */
  automated?: () => boolean;
  /** A manual tweak overrode the envelope while playing (grey marker; "Re-enable automation" in the menu). */
  overridden?: () => boolean;
  /** Arc colour (defaults to the accent). */
  color?: string;
  /** Size tier: `lg` 56 px for an effect's one or two main controls, `md` 38 px standard, `sm` 26 px trims. */
  size?: KnobSize;
}

export type KnobSize = 'lg' | 'md' | 'sm';
const DIM: Record<KnobSize, { s: number; stroke: number; cap: number; ptr: number }> = {
  lg: { s: 56, stroke: 4, cap: 30, ptr: 10 },
  md: { s: 38, stroke: 3, cap: 19, ptr: 7 },
  sm: { s: 26, stroke: 2.5, cap: 12, ptr: 5 },
};

/**
 * Press on a knob (FL Studio): left = drag up/down from where it is, Alt+left or middle = the
 * default, right = its menu. A double click is two presses, nothing more (FL: two quick nudges
 * never reset the value). The drag hides the pointer and gives it back where it pressed.
 */
function knobDown(e: PointerEvent, p: Pick<KnobProps, 't' | 'onStart' | 'onChange' | 'onEnd' | 'onReset' | 'onMenu'>) {
  e.stopPropagation();
  if (e.button === 2) { e.preventDefault(); p.onMenu?.(e.clientX, e.clientY); return; }
  if (e.button === 1 || (e.button === 0 && e.altKey)) { e.preventDefault(); p.onReset(); return; }
  if (e.button !== 0) return;
  e.preventDefault();
  let value = clamp(p.t(), 0, 1);
  p.onStart();
  knobDrag(e, e.currentTarget as Element, dy => {
    const next = clamp(value + dy / KNOB_TRAVEL, 0, 1);
    if (next === value) return;
    value = next;
    p.onChange(value);
  }, () => p.onEnd());
}

/** Knob in three size tiers (see `KnobSize`): drag ↕ (Ctrl or Shift = fine), wheel, Alt+click or middle click = default, right-click = menu. */
export function Knob(p: KnobProps) {
  const d = () => DIM[p.size ?? 'md'];
  const geo = () => { const s = d().s, r = s / 2 - d().stroke / 2 - 1.5; return { s, c: s / 2, r, L: 2 * Math.PI * r * 0.75, C: 2 * Math.PI * r }; };
  const arc = () => {
    const t = clamp(p.t(), 0, 1), z = p.zero ? p.zero() : 0, g = geo();
    return { dash: Math.abs(t - z) * g.L + 'px ' + g.C + 'px', off: -Math.min(t, z) * g.L + 'px', angle: -135 + t * 270 };
  };
  const down = (e: PointerEvent) => knobDown(e, p);
  const wheel = (e: WheelEvent) => {
    const d = e.deltaY || e.deltaX; if (!d) return;
    e.preventDefault(); e.stopPropagation();
    p.onWheel(clamp(p.t() + (d < 0 ? 1 : -1) * 0.02 * (e.shiftKey ? 0.2 : 1), 0, 1));
  };
  return (
    <div class={['knob ' + (p.size ?? 'md'), { auto: !!p.automated?.(), ovr: !!p.overridden?.() }]}>
      <div class="dial" style={{ width: geo().s + 'px', height: geo().s + 'px' }} onPointerDown={down} onWheel={wheel} onContextMenu={e => e.preventDefault()}
        title={p.title ?? t('d.ui.knob.tip')}>
        <svg width={geo().s} height={geo().s} viewBox={`0 0 ${geo().s} ${geo().s}`} style={{ position: 'absolute', inset: 0 }}>
          <circle cx={geo().c} cy={geo().c} r={geo().r} fill="none" transform={`rotate(135 ${geo().c} ${geo().c})`} style={{ stroke: 'var(--knob-track)', 'stroke-width': d().stroke + 'px', 'stroke-linecap': 'round', 'stroke-dasharray': `${geo().L}px ${geo().C}px` }} />
          <circle cx={geo().c} cy={geo().c} r={geo().r} fill="none" transform={`rotate(135 ${geo().c} ${geo().c})`} style={{ stroke: p.color ?? 'var(--blue)', 'stroke-width': d().stroke + 'px', 'stroke-linecap': 'round', 'stroke-dasharray': arc().dash, 'stroke-dashoffset': arc().off }} />
        </svg>
        <div class="cap" style={{ left: (geo().s - d().cap) / 2 + 'px', top: (geo().s - d().cap) / 2 + 'px', width: d().cap + 'px', height: d().cap + 'px' }} />
        <div class="ptr" style={{ left: geo().c - 1 + 'px', top: (geo().s - d().cap) / 2 + 'px', height: d().ptr + 'px', 'transform-origin': `1px ${d().cap / 2}px`, transform: `rotate(${arc().angle}deg)` }} />
        <Show when={p.automated?.()}><span class="autodot" title={t('d.ui.knob.auto')} /></Show>
        <Show when={!p.automated?.() && p.overridden?.()}><span class="autodot ovr" title={t('d.ui.knob.autoOvr')} /></Show>
      </div>
      <Show when={p.ends}>{e => <div class="ends"><span>{e()[0]}</span><span>{e()[1]}</span></div>}</Show>
      <span class="val">{p.text()}</span>
      <span class="lab">{p.label}</span>
    </div>
  );
}

/** Compact knob for dense rows (mixer slots, window headers): the same gestures as `Knob`. */
export function MiniKnob(p: { t: () => number; key: string; title: string; color?: string; onStart: () => void; onChange: (t: number) => void; onEnd: () => void; onReset: () => void; onWheel: (t: number) => void; onMenu?: (x: number, y: number) => void; automated?: () => boolean; overridden?: () => boolean }) {
  const R = 8, L = 2 * Math.PI * R * 0.75, C = 2 * Math.PI * R;
  const down = (e: PointerEvent) => knobDown(e, p);
  const wheel = (e: WheelEvent) => {
    const d = e.deltaY || e.deltaX; if (!d) return;
    e.preventDefault(); e.stopPropagation();
    p.onWheel(clamp(p.t() + (d < 0 ? 1 : -1) * 0.03 * (e.shiftKey ? 0.2 : 1), 0, 1));
  };
  const t = () => clamp(p.t(), 0, 1);
  return (
    <span class={['miniknob', { auto: !!p.automated?.(), ovr: !!p.overridden?.() }]} title={p.title} onPointerDown={down} onWheel={wheel} onContextMenu={e => e.preventDefault()} onClick={e => e.stopPropagation()}>
      <svg width="22" height="22" viewBox="0 0 22 22">
        <circle cx="11" cy="11" r={R} fill="none" transform="rotate(135 11 11)" style={{ stroke: 'var(--knob-track)', 'stroke-width': '2.5px', 'stroke-linecap': 'round', 'stroke-dasharray': `${L}px ${C}px` }} />
        <circle cx="11" cy="11" r={R} fill="none" transform="rotate(135 11 11)" style={{ stroke: p.color ?? 'var(--blue)', 'stroke-width': '2.5px', 'stroke-linecap': 'round', 'stroke-dasharray': `${t() * L}px ${C}px` }} />
        <line x1="11" y1="11" x2="11" y2="5" style={{ stroke: 'var(--fg-hi)', 'stroke-width': '1.6px', 'stroke-linecap': 'round' }} transform={`rotate(${-135 + t() * 270} 11 11)`} />
      </svg>
    </span>
  );
}

/** Segmented choice (catalog `options`): one button per option. */
export function Segmented(p: { options: string[]; value: () => number; pick: (i: number) => void; title?: string; label?: string; danger?: number; small?: boolean; color?: string; onMenu?: (x: number, y: number) => void }) {
  return (
    <div class="segp" title={p.title} onContextMenu={e => { e.preventDefault(); p.onMenu?.(e.clientX, e.clientY); }}>
      <Show when={p.label}><span class="lab">{p.label}</span></Show>
      <div class={['seg2', { small: !!p.small }]}>
        <For each={p.options}>{(o, i) => (
          <button class={{ on: Math.round(p.value()) === i(), danger: p.danger === i() }}
            style={Math.round(p.value()) === i() && p.color && p.danger !== i() ? { background: p.color + '38', color: `color-mix(in srgb, ${p.color} 55%, var(--fg-hi))` } : {}}
            onClick={() => p.pick(i())}>{o}</button>
        )}</For>
      </div>
    </div>
  );
}

/**
 * A number you can drag (↕, Shift = fine), wheel, or double-click to type. `drag` maps a start
 * value and pixel delta to a value; `apply` receives begin/move/end for drags and 'set' for typed values.
 */
export function NumField(p: {
  label: string; value: () => number; text: (v: number) => string; drag: (v0: number, dpx: number) => number;
  parse: (s: string) => number | null; apply: (v: number, mode: 'begin' | 'move' | 'end' | 'set' | 'wheel') => void;
  disabled?: () => boolean; title?: string; color?: string; onMenu?: (x: number, y: number) => void; width?: number;
}): JSX.Element {
  const [edit, setEdit] = createSignal(false);
  let input!: HTMLInputElement;
  const down = (e: PointerEvent) => {
    if (p.disabled?.()) return;
    if (e.button === 2) { e.preventDefault(); e.stopPropagation(); p.onMenu?.(e.clientX, e.clientY); return; }
    if (e.button !== 0 || edit()) return;
    e.preventDefault(); e.stopPropagation();
    if (dblCheck('nf' + p.label)) { setEdit(true); setTimeout(() => { input?.focus(); input?.select(); }, 0); return; }
    const v0 = p.value(), sy = e.clientY, sx = e.clientX;
    let started = false;
    track(ev => {
      const d = ((ev.clientX - sx) + (sy - ev.clientY)) * fineMul(ev);
      if (!started) { if (Math.abs(d) < 2) return; started = true; p.apply(v0, 'begin'); }
      p.apply(p.drag(v0, d), 'move');
    }, () => { if (started) p.apply(p.value(), 'end'); }, 'ns-resize');
  };
  const wheel = (e: WheelEvent) => {
    if (p.disabled?.()) return;
    const d = e.deltaY || e.deltaX; if (!d) return;
    e.preventDefault(); e.stopPropagation();
    p.apply(p.drag(p.value(), (d < 0 ? 1 : -1) * (e.shiftKey ? 1 : 5)), 'wheel');
  };
  const done = (ok: boolean) => {
    if (ok) { const v = p.parse(input.value); if (v != null && isFinite(v)) p.apply(v, 'set'); }
    setEdit(false);
  };
  return (
    <div class={['numf', { dis: !!p.disabled?.() }]} title={p.title ?? t('d.ui.num.tip')} style={p.width ? { width: p.width + 'px' } : {}}
      onPointerDown={down} onWheel={wheel} onContextMenu={e => e.preventDefault()}>
      <span class="lab">{p.label}</span>
      <Show when={edit()} fallback={<span class="v" style={p.color ? { color: p.color } : {}}>{p.disabled?.() ? '—' : p.text(p.value())}</span>}>
        <input ref={input} value={p.text(p.value()).replace(/[^\d.,+\-k]/gi, '')} onKeyDown={e => { e.stopPropagation(); if (e.key === 'Enter') done(true); if (e.key === 'Escape') done(false); }}
          onBlur={() => done(true)} onPointerDown={e => e.stopPropagation()} />
      </Show>
    </div>
  );
}

/** "1.2k", "1200 Hz", "-3,5" → number. */
export function parseNum(s: string): number | null {
  const m = s.trim().replace(',', '.').match(/^([+-]?\d*\.?\d+)\s*(k)?/i);
  if (!m) return null;
  return parseFloat(m[1]) * (m[2] ? 1000 : 1);
}
