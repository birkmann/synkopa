// The MIXER picker in the header of the sample and channel windows (FL's FX-track box): a list of
// the mixer inserts, and the mouse wheel over it steps through them (down = next), one undo
// step per burst of wheel ticks.
import { onCleanup } from '../lib/reactive';
import type { Id, Op } from '../api/types';
import { t } from '../lib/i18n';
import { routeToFreeInsert } from '../lib/mixer';
import { commit, Gesture, wheelEdit } from '../state/edit';
import { track } from './drag';
import { allocId, insName, rawOf, S } from '../state/store';
import { followInsert, showInsert } from '../state/mixView';
import { openMenu, say, setU, type MenuItem } from '../state/ui';

/** What an insert choice is made of: shared by the picker and the Channel Rack's mixer box. */
export interface InsertChoice {
  /** The insert chosen, or null for `nullLabel` (e.g. "like the clip's track"). */
  value: Id | null;
  /** When given, null is a choice too, listed first. */
  nullLabel?: string;
  /** The ops that route to `id`. */
  ops: (id: Id | null) => Op[];
  /** Undo label. */
  label: string;
  /** Wheel gesture key (one per window or row). */
  wheelKey: string;
  /** Master can be picked (a track can play into it; a channel's null already means "its track"). */
  master?: boolean;
  /** What a free insert of its own is named and coloured after (FL's route to a free mixer track): see `pickFreeInsert`. */
  free?: { name: string; color: string };
}

const choiceIds = (p: InsertChoice): (Id | null)[] => [...(p.nullLabel != null ? [null] : []), ...S.project.inserts.filter(m => p.master || m.id !== 0).map(m => m.id)];
const choiceName = (p: InsertChoice, id: Id | null) => { const m = id == null ? undefined : S.project.inserts.find(x => x.id === id); return m ? insName(m) : p.nullLabel ?? ''; };
/** The mixer selects the insert picked and scrolls its strip into view (where it shows), so the box's wheel walks the mixer. */
const select = (id: Id | null) => { if (id != null) { setU('mixSel', id); followInsert(id); } };

/** Routes to `id` (one undo step) and selects that insert in the mixer. */
export function pickInsert(p: InsertChoice, id: Id | null) {
  commit(p.ops(id), p.label);
  select(id);
  say(t('d.smp.routedTo', { name: choiceName(p, id) }));
}

/**
 * FL: route it to a mixer insert of its own: the first free one (no effects, nothing routed to it),
 * else a new one, named and coloured after the channel or sample. One undo step; the mixer opens
 * (when hidden) on that insert, selected and scrolled into view, so its effects can go on next.
 */
export function pickFreeInsert(p: InsertChoice) {
  if (!p.free) return;
  const plan = routeToFreeInsert(rawOf(S.project), p.free.name, p.free.color, allocId, p.ops);
  commit(plan.ops, p.label);
  showInsert(plan.insert.id);
  const n = S.project.inserts.findIndex(m => m.id === plan.insert.id);
  say(t(plan.created ? 'd.smp.freeNew' : 'd.smp.freeTo', { name: p.free.name, n }));
}

/** The mouse wheel over an insert choice: up = the next (higher) insert, down = the previous, like dragging up / down (FL's FX-track box). */
export function wheelInsert(p: InsertChoice, e: WheelEvent) {
  e.preventDefault();
  e.stopPropagation();
  const d = e.deltaY || e.deltaX;
  if (!d) return;
  const l = choiceIds(p), i = l.indexOf(p.value), j = Math.min(l.length - 1, Math.max(0, i + (d < 0 ? 1 : -1)));
  if (i < 0 || j === i) return;
  wheelEdit(p.wheelKey, p.label, p.ops(l[j]));
  select(l[j]);
  say(t('d.smp.routedTo', { name: choiceName(p, l[j]) }));
}

/** Vertical travel (px) per insert while dragging the box. */
export const INSERT_DRAG_STEP = 10;
/** The insert `steps` away from `value` in the box's list (drag up = higher numbers, FL), clamped to it. */
export function insertAfterDrag(p: InsertChoice, from: Id | null, steps: number): Id | null {
  const l = choiceIds(p), i = l.indexOf(from);
  if (i < 0) return from;
  return l[Math.min(l.length - 1, Math.max(0, i + steps))];
}
/** Set by a drag on a box, so the click that ends the press does not open its menu. */
let dragged = false;
/** Cancels a click's menu still waiting for a possible double-click (a drag that starts then wins). */
let cancelPendingMenu: (() => void) | null = null;

/**
 * FL's FX-track box: press and drag up / down to step through the inserts (the wheel does the
 * same one at a time). One undo step for the whole drag; a press that does not move is a click.
 */
export function insertBoxDown(p: () => InsertChoice) {
  return (e: PointerEvent) => {
    e.stopPropagation();
    if (e.button !== 0) return;
    // the route at the press: the drag counts from it (`p()` can be live props that follow each step)
    const c0 = p(), from = c0.value, sy = e.clientY;
    let g: Gesture | null = null, cur = from;
    track(ev => {
      const steps = Math.trunc((sy - ev.clientY) / INSERT_DRAG_STEP);
      if (!g && Math.abs(sy - ev.clientY) < 4) return;
      if (!g) { g = new Gesture(c0.label); cancelPendingMenu?.(); }
      dragged = true;
      const next = insertAfterDrag(c0, from, steps);
      if (next === cur) return;
      cur = next;
      g.update(c0.ops(next));
      select(next);
      say(t('d.smp.routedTo', { name: choiceName(c0, next) }));
    }, () => { g?.end(); setTimeout(() => { dragged = false; }, 0); }, 'ns-resize');
  };
}

/** The box's text: the insert's number in the mixer, M for Master, — for the null choice (FL's FX-track box). */
export function insertBoxLabel(p: InsertChoice): string {
  if (p.value == null) return '—';
  const i = S.project.inserts.findIndex(m => m.id === p.value);
  return i < 0 ? '?' : i === 0 ? 'M' : String(i);
}

/** The list a click on an insert box opens: the null choice, a free insert of its own, then every insert. */
export function insertChoiceMenu(p: InsertChoice, title: string, x: number, y: number) {
  const items: MenuItem[] = [{ t: 'title', label: title }];
  if (p.nullLabel != null) items.push({ t: 'item', label: p.nullLabel, kbd: p.value == null ? '✓' : '', act: () => pickInsert(p, null) });
  if (p.free) items.push({ t: 'item', label: t('d.smp.freeOpt'), kbd: t('d.smp.dblClick'), act: () => pickFreeInsert(p) });
  items.push({ t: 'sep' });
  S.project.inserts.forEach((m, i) => { if (i > 0 || p.master) items.push({ t: 'item', label: i === 0 ? 'Master' : i + ' · ' + m.name, kbd: p.value === m.id ? '✓' : '', act: () => pickInsert(p, m.id) }); });
  openMenu(x, y, items, Math.min(window.innerHeight - 20, 60 + items.length * 26));
}

/**
 * Click / double-click of an insert box, shared by the Channel Rack and the editor headers. One
 * click opens `menu` (after the double-click window), a double-click routes to a free insert of
 * its own when it has none (FL), else shows that insert in the mixer.
 */
export function insertBoxClick(p: () => InsertChoice, menu: (r: DOMRect) => void) {
  let timer = 0;
  onCleanup(() => clearTimeout(timer));
  return (e: MouseEvent) => {
    if (dragged) { dragged = false; return; }
    if (timer) {
      clearTimeout(timer); timer = 0;
      const c = p();
      if (c.value == null && c.free) pickFreeInsert(c); else showInsert(c.value);
      return;
    }
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    timer = window.setTimeout(() => { timer = 0; cancelPendingMenu = null; menu(r); }, 250);
    cancelPendingMenu = () => { clearTimeout(timer); timer = 0; cancelPendingMenu = null; };
  };
}

/** The MIXER box in the sample and channel window headers: the insert's number in the Channel Rack's box, its name beside it. */
export function InsertPicker(props: InsertChoice & { title: string }) {
  const name = () => { const m = props.value == null ? undefined : S.project.inserts.find(x => x.id === props.value); return m ? (m.id === 0 ? 'Master' : m.name) : props.nullLabel ?? ''; };
  const click = insertBoxClick(() => props, r => insertChoiceMenu(props, props.label, r.left, r.bottom + 2));
  return (
    <button class="chip inspick" title={props.title + '\n' + t('d.smp.mixer.boxTip')} aria-haspopup="menu" onPointerDown={insertBoxDown(() => props)} onClick={click} onWheel={e => wheelInsert(props, e)}>
      {t('a.mn.mixer')}
      <span class={['cins', { auto: props.value == null }]}>{insertBoxLabel(props)}</span>
      <span class="insnm ell">{name()}</span>
    </button>
  );
}
