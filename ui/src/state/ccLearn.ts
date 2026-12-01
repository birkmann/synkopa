import { createSignal } from '../lib/reactive';
import { be } from '../api/backend';
import { RESERVED_CCS, type AutoTarget, type MidiMap } from '../api/types';
import { commit, settled } from './edit';
import { allocId, S } from './store';
import { say } from './ui';
import { readTarget, normalize, targetKey } from '../lib/automation';
import { t as tl } from '../lib/i18n';

/**
 * MIDI learn (FL Studio's "Link to controller"): the shared parameter menu arms a learn,
 * the next controller the user moves binds to that parameter, and the binding is saved
 * with the project. The engine owns pickup + glide; this module only chooses the target
 * and builds the `setCcMaps` op.
 */
const [learning, setLearning] = createSignal<{ target: AutoTarget; label: string; anchor?: number } | null>(null);
/** While armed: every incoming CC binds to this target (the banner says so). */
export const ccLearning = learning;
/** Disarms without binding (the banner's button, Esc — handled in App's key chain, after
 * menus and modals, so an open popup still closes first). */
export const cancelCcLearn = () => setLearning(null);

/** The CC map that drives `target` (the menu shows its number and a remove item). */
export const ccMapOf = (target: AutoTarget) => S.project.ccMaps?.find(m => targetKey(m.target) === targetKey(target));

let started = false;
/** Call once at app start (App onMount): listens for controller changes. Esc is App's own
 * key chain's business (it owns menus, modals and renames). */
export async function startCcLearn() {
  if (started) return; started = true;
  // the mock's `on` resolves async: an awaited subscription is part of the contract a
  // test relies on (a CC sent before it resolves would be dropped, like a deviceless app)
  await be().on('midi-cc', (ev: { cc: number; value: number }) => {
    const arm = learning();
    if (!arm) return;
    void finish(arm, ev.cc);
  });
}

/** Arms the learn for one parameter: the banner waits for a controller move. A hosted
 * plugin parameter keeps its value out of the project, so its menu passes the live
 * normalized value as `anchor` (project targets read their own). */
export function armCcLearn(target: AutoTarget, label: string, anchor?: number) {
  setLearning({ target, label, anchor });
}

/** The plain-object CC maps of the current project (store proxies do not survive being
 * cloned into an op on their way to the engine). */
function plainMaps(): MidiMap[] {
  return (S.project.ccMaps ?? []).map(m => ({ ...m, target: { ...m.target } }));
}

/** After a project lands (new, opened, template, recovery): an armed learn belonged to the
 * previous project, so disarm it. The project's own bindings are inert on the audio thread
 * until their pickup anchors arrive, and those are armed where every whole state lands
 * (`armArrivedCcBindings`, `ccArm.ts`) — by the time this runs, the state already did. */
export function afterProjectChange() {
  setLearning(null);
}

async function finish(arm: { target: AutoTarget; label: string; anchor?: number }, cc: number) {
  if (RESERVED_CCS.includes(cc)) {
    // keep the arm: the pedal and the wheels keep their fixed meanings, the user should
    // move the control they meant
    say(tl('a.au.ccReserved', { cc }));
    return;
  }
  setLearning(null);
  // the pickup anchor: the engine keeps it per CC number until the binding's first event,
  // so queueing it after the op is as good as before (no S.project read past an await —
  // a project change mid-learn cannot poison the op)
  let anchor = arm.anchor;
  if (anchor == null) {
    const cur = readTarget(S.project, arm.target);
    if (cur != null) anchor = normalize(S.project, S.catalog, arm.target, cur);
  }
  const rest = plainMaps().filter(m => m.cc !== cc && targetKey(m.target) !== targetKey(arm.target));
  const maps: MidiMap[] = [...rest, { id: allocId(), cc, target: { ...arm.target }, min: 0, max: 1, enabled: true }];
  // the guard drops the queued op if the project was replaced while it sat in the queue
  // (a projectOpen in flight): the maps were read from the old project and die with it
  const projRev = S.revision;
  const accepted = await commit([{ op: 'setCcMaps', maps }], tl('a.au.ccLearned', { label: arm.label, cc }), () => S.revision === projRev);
  // the anchor follows the binding: no op (dropped or refused), no anchor. It names the
  // revision the anchor was READ at — before the learn's own edit, which moves the revision
  // too: the engine drops an anchor only once a project was opened or created after the
  // revision it names, so a delayed arm cannot poison the same CC's binding in a project
  // loaded since (that project's load path armed its own).
  if (accepted && anchor != null && Number.isFinite(anchor)) {
    await be().armMidiCc(cc, Math.min(Math.max(anchor, 0), 1), projRev);
  }
  await settled();
  // only a backend-accepted edit may say so: a refusal already resynced (and the engine's
  // error was shown), and a dropped op belongs to a project that no longer exists
  if (accepted) say(tl('a.au.ccLearned', { label: arm.label, cc }));
}

/** Removes the binding that drives `target` (the parameter menu's remove item). */
export function removeCcMap(target: AutoTarget, label: string) {
  const rest = plainMaps().filter(m => targetKey(m.target) !== targetKey(target));
  commit([{ op: 'setCcMaps', maps: rest }], tl('a.au.ccRemoved', { label }));
}
