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
    const n = { ...c, stretch: Math.min(STRETCH_MAX, Math.max(STRETCH_MIN, stretch)) };
    // the warp map rides the baseline it was pinned against: the destinations scale with
    // the stretch so every segment's slope stays exactly what was pinned
    const f = (n.stretch as number) / oldStretch;
    n.warp = c.warp?.map(w => ({ at: w.at, to: w.to * f }));
    if (n.stretch === 1) delete (n as Clip).stretch;
    return [[i, n]];
  });
}
