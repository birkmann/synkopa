import { STRETCH_MIN, STRETCH_MAX, TOTAL_BEATS, type Clip, type Project } from '../api/types';

/** Changes for a constant global BPM edit. Mirror engine ops.rs.
 * In both modes preserve source seconds = beats × 60 / BPM / stretch.
 * No mutations until all clips pass validation. A tempo map is a separate workflow.
 */
export function tempoClipChanges(p: Project, bpm: number): [number, Clip][] {
  if (!(bpm >= 20 && bpm <= 999)) throw new Error('bpm must be 20..999');
  if (p.tempoPoints?.length || bpm === p.bpm) return [];
  const ratio = bpm / p.bpm;
  return p.clips.flatMap((c, i): [number, Clip][] => {
    if (c.kind !== 'audio') return [];
    if (!c.followTempo) {
      const len = c.len * ratio;
      if (ratio > 1 && c.start + len > TOTAL_BEATS + 1e-9) throw new Error(`clip ${c.id}: tempo change would extend audio beyond the Playlist`);
      return [[i, { ...c, offset: c.offset * ratio, len }]];
    }
    const oldStretch = c.stretch ?? 1;
    const stretch = oldStretch / ratio;
    if (stretch < STRETCH_MIN - 1e-9 || stretch > STRETCH_MAX + 1e-9) throw new Error(`clip ${c.id}: tempo change exceeds stretch range`);
    // the warp map rides the baseline: its destinations scale with the stretch, and so does
    // every segment's slope, so a steep or shallow segment can leave the range on its own
    if (c.warp?.length) {
      const dur = p.sources.find(s => s.id === c.ref)?.dur ?? 0;
      const g = stretch / oldStretch;
      let prev: [number, number] = [0, 0];
      for (const nx of [...c.warp.map((w): [number, number] => [w.at, w.to * g]), [dur, dur * stretch] as [number, number]]) {
        const d = nx[0] - prev[0];
        if (d > 0) {
          const r = (nx[1] - prev[1]) / d;
          if (r < STRETCH_MIN - 1e-9 || r > STRETCH_MAX + 1e-9) throw new Error(`clip ${c.id}: tempo change would stretch a warp segment outside ${STRETCH_MIN}..${STRETCH_MAX}`);
        }
        prev = nx;
      }
    }
    const n = { ...c, stretch: Math.min(STRETCH_MAX, Math.max(STRETCH_MIN, stretch)) };
    const f = (n.stretch as number) / oldStretch;
    n.warp = c.warp?.map(w => ({ at: w.at, to: w.to * f }));
    if (n.stretch === 1) delete (n as Clip).stretch;
    return [[i, n]];
  });
}
