//! The audio thread. Everything here runs inside the device callback (or the offline renderer):
//! no allocation, no blocking locks, no I/O. Structures arrive pre-built through [`Cmd`] and
//! leave through [`Garbage`] so they are freed elsewhere.

use std::sync::atomic::{
    AtomicBool, AtomicU32, AtomicU64,
    Ordering::{Acquire, Relaxed, Release},
};
use std::sync::Arc;
use std::time::Instant;

use crate::model::{FxKind, Id, SamplerState};
use crate::plug::{PlugBank, PlugInst};
use crate::poly::{Patch, SynthBank, SynthInst};
use crate::processor::{ParamBlock, ProcessCtx, Processor, METERS};
use crate::sources::Audio;
use crate::synth::{Dest, NoteEnd, VoiceKind, VoicePool};

pub const MAX_INSERTS: usize = 128;
pub const WATCH_SLOTS: usize = 8;
pub const TAP_CAPACITY: usize = 16384;
/// RMS meter ballistics: the one-pole time constant on the block mean-square.
const RMS_TAU: f32 = 0.15;

/// Steps the insert's stored RMS square one block toward zero mean-square — what a silent
/// block feeds the envelope. Runs on the idle/skip paths, where the fader block (and with it
/// the usual update) is skipped, so a finished sound decays instead of holding its level.
fn rms_toward_silence(shared: &Shared, k: usize, n: usize, sr: f32) {
    if k >= MAX_INSERTS {
        return;
    }
    let bt = n as f32 / sr.max(1.0);
    let a = bt / (RMS_TAU + bt);
    for q in [&shared.rms_sq[k].0, &shared.rms_sq[k].1] {
        let s = fget(q);
        q.store((s * (1.0 - a)).to_bits(), Relaxed);
    }
}

// ------------------------------------------------------------------ shared state

/// Lock-free numbers the audio thread publishes for the UI.
pub struct Shared {
    beat: AtomicU64,
    /// The beat being heard now (f64 bits): `beat` minus the mixer's playback latency.
    heard: AtomicU64,
    pub playing: AtomicBool,
    pub recording: AtomicBool,
    /// The input ring may still receive the delayed end of a take after Stop or punch-out.
    pub(crate) finishing_take: AtomicBool,
    pub stopped_at_end: AtomicBool,
    in_level: AtomicU32,
    cpu: AtomicU32,
    /// Output underruns since the engine started: callbacks that took longer than the audio
    /// they rendered lasts (the device ran dry, a click), plus xruns the driver reported.
    underruns: AtomicU32,
    preview_pos: AtomicU32,
    /// Beats into the previewed pattern (f64 bits); negative when no pattern preview runs.
    pat_beat: AtomicU64,
    /// Which loop the pattern playhead answers for (bumped on every PatPlay/PatRange): a
    /// pattern recorder armed before the switch ignores beats of the loop still running.
    pat_gen: AtomicU64,
    /// Per insert *index*: (L, R) peak since last read.
    meters: Vec<(AtomicU32, AtomicU32)>,
    /// Per insert *index*: (L, R) smoothed mean-square (RMS²). A one-pole on the block
    /// mean-square, written by the audio callback and faded toward silence on read while
    /// nothing plays, so a stopped strip does not freeze at its last level.
    rms_sq: Vec<(AtomicU32, AtomicU32)>,
    gr: Vec<AtomicU32>,
    fx_meters: Vec<[AtomicU32; METERS]>,
    pub sample_rate: AtomicU32,
    /// Round-trip latency of the audio device in frames (what is heard → when it is
    /// captured), published by the device layer. Recordings are moved earlier by it.
    io_latency: AtomicU32,
    /// Round-trip samples the device layer measured while the current take was capturing
    /// (sum, count): the take is aligned with their mean, not with the estimate at its start.
    take_lat_sum: AtomicU64,
    take_lat_n: AtomicU32,
    /// Beat where input capture began (f64 bits; NaN until the audio thread has started it).
    rec_start: AtomicU64,
    /// The mix assistant listens (`crate::masking`): while playing, every non-master insert's
    /// post-fader output goes to its mask tap.
    pub assist: AtomicBool,
    /// The program volume (FL Studio's toolbar main volume) as a linear gain: the device layer
    /// scales everything the app plays by it — the mix, the click, sample and pattern previews —
    /// after the Master insert. Not part of the project and not applied to offline renders.
    program_gain: AtomicU32,
}

/// A callback that took longer (seconds) than the audio it rendered lasts: the device played
/// out what it had before this block arrived.
fn missed_deadline(spent: f32, period: f32) -> bool {
    spent > period
}

fn fset(a: &AtomicU32, v: f32) {
    a.store(v.to_bits(), Relaxed)
}
fn fget(a: &AtomicU32) -> f32 {
    f32::from_bits(a.load(Relaxed))
}
fn fmax(a: &AtomicU32, v: f32) {
    if v > fget(a) {
        fset(a, v)
    }
}

impl Shared {
    pub fn new() -> Self {
        Self {
            beat: AtomicU64::new(0f64.to_bits()),
            heard: AtomicU64::new(0f64.to_bits()),
            playing: AtomicBool::new(false),
            recording: AtomicBool::new(false),
            finishing_take: AtomicBool::new(false),
            stopped_at_end: AtomicBool::new(false),
            in_level: AtomicU32::new(0),
            assist: AtomicBool::new(true),
            cpu: AtomicU32::new(0),
            underruns: AtomicU32::new(0),
            preview_pos: AtomicU32::new((-1f32).to_bits()),
            pat_beat: AtomicU64::new((-1f64).to_bits()),
            pat_gen: AtomicU64::new(0),
            meters: (0..MAX_INSERTS).map(|_| (AtomicU32::new(0), AtomicU32::new(0))).collect(),
            rms_sq: (0..MAX_INSERTS).map(|_| (AtomicU32::new(0), AtomicU32::new(0))).collect(),
            gr: (0..WATCH_SLOTS).map(|_| AtomicU32::new(0)).collect(),
            fx_meters: (0..WATCH_SLOTS).map(|_| std::array::from_fn(|_| AtomicU32::new(0))).collect(),
            sample_rate: AtomicU32::new(48000),
            io_latency: AtomicU32::new(0),
            take_lat_sum: AtomicU64::new(0),
            take_lat_n: AtomicU32::new(0),
            rec_start: AtomicU64::new(f64::NAN.to_bits()),
            program_gain: AtomicU32::new(1f32.to_bits()),
        }
    }
    /// The program volume's linear gain (see the field); the device layer reads it every callback.
    pub fn program_gain(&self) -> f32 {
        fget(&self.program_gain)
    }
    pub fn set_program_gain(&self, g: f32) {
        fset(&self.program_gain, if g.is_finite() { g.max(0.0) } else { 1.0 });
    }
    /// The beat the audio thread is rendering (the timeline position of the next block).
    pub fn beat(&self) -> f64 {
        f64::from_bits(self.beat.load(Relaxed))
    }
    /// The beat coming out of the mixer now: [`Shared::beat`] minus the playback latency
    /// (plugin delay compensation + master chain), never before where playback started.
    /// This is what the playhead shows.
    pub fn heard_beat(&self) -> f64 {
        f64::from_bits(self.heard.load(Relaxed))
    }
    pub fn take_meter(&self, idx: usize) -> (f32, f32) {
        let (l, r) = &self.meters[idx];
        (f32::from_bits(l.swap(0, Relaxed)), f32::from_bits(r.swap(0, Relaxed)))
    }
    /// The insert's smoothed RMS (L, R): a one-pole mean-square envelope, read without
    /// changing it. The audio thread alone writes it, with or without the transport: a live
    /// keyboard or input sounds while stopped, and a silent strip decays on the idle/skip
    /// paths ([`rms_toward_silence`]).
    pub fn take_rms(&self, idx: usize) -> (f32, f32) {
        let (l, r) = &self.rms_sq[idx];
        (f32::from_bits(l.load(Relaxed)).sqrt(), f32::from_bits(r.load(Relaxed)).sqrt())
    }
    pub fn take_in_level(&self) -> f32 {
        f32::from_bits(self.in_level.swap(0, Relaxed))
    }
    pub fn cpu(&self) -> f32 {
        fget(&self.cpu)
    }
    /// Output underruns counted since the engine started (late callbacks + driver xruns).
    /// Never reset here: the UI shows the count since its own reset.
    pub fn underruns(&self) -> u32 {
        self.underruns.load(Relaxed)
    }
    /// Counts one output underrun. Lock-free; the device layer calls it for an xrun the driver
    /// reports (possibly from the audio thread).
    pub fn add_underrun(&self) {
        self.underruns.fetch_add(1, Relaxed);
    }
    pub fn preview_pos(&self) -> f32 {
        fget(&self.preview_pos)
    }
    /// Beats into the pattern the loop preview plays, or a negative number when it is stopped.
    pub fn pat_beat(&self) -> f64 {
        f64::from_bits(self.pat_beat.load(Relaxed))
    }
    /// Which loop the pattern playhead answers for (see [`Cmd::PatPlay`]). Read it before
    /// [`Shared::pat_beat`]: once a generation is seen, the beat read after it belongs to
    /// that loop (the audio thread publishes the loop's position before its generation).
    pub fn pat_gen(&self) -> u64 {
        self.pat_gen.load(Acquire)
    }
    pub fn fx_meters(&self, slot: usize) -> [f32; METERS] {
        std::array::from_fn(|i| fget(&self.fx_meters[slot][i]))
    }
    pub fn gr(&self, slot: usize) -> f32 {
        fget(&self.gr[slot])
    }
    /// Device round trip in frames: output latency + input latency (+ any input backlog).
    pub fn set_io_latency(&self, frames: u32) {
        self.io_latency.store(frames, Relaxed)
    }
    pub fn io_latency(&self) -> u32 {
        self.io_latency.load(Relaxed)
    }
    /// One round trip (frames, calibration offset included) measured by the device layer for
    /// the input consumed in this callback. Kept only while a take is capturing (call it
    /// before [`Rt::process`]); the take is aligned with the mean of these samples, so an
    /// estimate that had not settled when the take started (input just opened) does not
    /// shift it. Lock-free; no allocation.
    pub fn add_take_latency(&self, frames: u32) {
        if self.recording.load(Relaxed) {
            self.take_lat_sum.fetch_add(frames as u64, Relaxed);
            self.take_lat_n.fetch_add(1, Relaxed);
        }
    }
    /// Forgets the samples of the previous take (a new take is about to start).
    pub fn reset_take_latency(&self) {
        self.take_lat_n.store(0, Relaxed);
        self.take_lat_sum.store(0, Relaxed);
    }
    /// Mean round trip measured while the current take captured, if anything was measured.
    pub fn take_latency(&self) -> Option<u32> {
        let n = self.take_lat_n.load(Relaxed);
        (n > 0).then(|| (self.take_lat_sum.load(Relaxed) as f64 / n as f64).round() as u32)
    }
    /// Beat where the audio thread began capturing the current take (NaN = not yet).
    pub fn rec_start(&self) -> f64 {
        f64::from_bits(self.rec_start.load(Relaxed))
    }
    pub(crate) fn set_rec_start(&self, beat: f64) {
        self.rec_start.store(beat.to_bits(), Relaxed)
    }
}

impl Default for Shared {
    fn default() -> Self {
        Self::new()
    }
}

// ------------------------------------------------------------------ graph

/// Non-finite samples (NaN, ±inf) become silence. No allocation; one pass.
#[inline]
pub(crate) fn finite_or_silent(x: &mut [f32]) {
    for v in x {
        if !v.is_finite() {
            *v = 0.0;
        }
    }
}

pub struct FxSlot {
    pub id: Id,
    /// Which effect this slot runs: a same-id rebuild of the same kind (a bypass flip, new
    /// params) keeps the running processor — its tail must not die at the graph swap.
    pub kind: FxKind,
    pub bypass: bool,
    /// Dry/wet 0..1.
    pub mix: f32,
    /// Wet scale for the bypass declick (`run_chain` ramps it over ~5 ms on a flip).
    fade: f32,
    /// Weight of the dry path's latency delay in a bypass release: 1.0 keeps it delayed
    /// (aligned with the still-late wet while the wet fades out), and `run_chain` ramps it
    /// to 0 in a second declick once the wet is gone — dropping the delay in one step would
    /// click (a phase jump of the whole latency).
    dly_fade: f32,
    /// `None` = "take the running processor with this id from the current graph".
    pub proc: Option<Box<dyn Processor>>,
    pub params: Option<ParamBlock>,
    /// Delays the dry path by the effect's latency, so dry/wet blends line up.
    dly_l: Vec<f32>,
    dly_r: Vec<f32>,
    dly_w: usize,
    /// Sidechain: index of the insert whose post-fader output (`Graph::keys`) this effect
    /// listens to (`Processor::process_keyed`).
    pub key: Option<usize>,
}

impl FxSlot {
    /// `latency` in samples (allocates; call off the audio thread).
    pub fn new(
        id: Id,
        kind: FxKind,
        bypass: bool,
        mix: f32,
        proc: Option<Box<dyn Processor>>,
        params: Option<ParamBlock>,
        latency: usize,
    ) -> Self {
        Self {
            id,
            kind,
            bypass,
            mix,
            fade: if bypass { 0.0 } else { 1.0 },
            dly_fade: if bypass { 0.0 } else { 1.0 },
            proc,
            params,
            dly_l: vec![0.0; latency],
            dly_r: vec![0.0; latency],
            dly_w: 0,
            key: None,
        }
    }

    pub fn with_key(mut self, key: Option<usize>) -> Self {
        self.key = key;
        self
    }

    fn delay_dry(&mut self, l: &mut [f32], r: &mut [f32]) {
        let n = self.dly_l.len();
        for (x, y) in l.iter_mut().zip(r.iter_mut()) {
            let w = self.dly_w;
            *x = std::mem::replace(&mut self.dly_l[w], *x);
            *y = std::mem::replace(&mut self.dly_r[w], *y);
            self.dly_w = if w + 1 == n { 0 } else { w + 1 };
        }
    }

    /// Drops the dry-path delay line once its release is over: nothing reads it any more
    /// (an un-bypass rebuild swaps in a fresh, zeroed one of the effect's latency).
    fn clear_delay(&mut self) {
        self.dly_l.clear();
        self.dly_r.clear();
        self.dly_w = 0;
    }
}

pub struct InsertRt {
    pub id: Id,
    pub gain: f32,
    pub pan: f32,
    /// Stereo width (M/S side gain): 0 mono, 1 unchanged, 2 extra wide.
    pub width: f32,
    w_cur: f32,
    pub on: bool,
    pub fx: Vec<FxSlot>,
    g_cur: f32,
    pub(crate) l: Vec<f32>,
    pub(crate) r: Vec<f32>,
    /// Latency compensation: extra delay so this insert lines up with the slowest one.
    pdc_l: Vec<f32>,
    pdc_r: Vec<f32>,
    pdc_w: usize,
    /// The compensation delay is in the signal path: only while something plays (song or
    /// pattern loop), where inserts must line up. Stopped, what is played live (a step click,
    /// the typing keyboard, MIDI) is heard at once instead of waiting for the slowest insert.
    pdc_on: bool,
    dry_l: Vec<f32>,
    dry_r: Vec<f32>,
    /// Samples the insert's input has been exact digital silence (see [`gate`]).
    quiet: usize,
    /// The chain has been silent longer than its tail and its state is settled: it is skipped.
    parked: bool,
    /// `quiet` at which even the PDC delay line holds only zeros (valid while `parked`).
    idle_at: usize,
    /// Set for the block just processed when the insert contributed nothing.
    idle: bool,
    /// Something wrote into `l`/`r` this block (the chain, the fader, the PDC line, a track
    /// or a send): they have to be zeroed before the next one. While nothing wrote, they are
    /// known zeros and `gate` can skip its silence scan.
    pub(crate) dirty: bool,
    /// Low-latency monitoring: this insert carries the live input of the armed track. Its
    /// effects with latency are skipped, its PDC delay runs *before* the chain (on the
    /// playback only, see `Graph::mon`) and the live input goes through undelayed.
    low_lat: bool,
    /// Routing (see `crate::routing`): processed after every insert sending into it.
    pub level: usize,
    /// The output goes into the master (else only where it sends).
    pub to_master: bool,
    /// Post-fader sends to other inserts.
    pub sends: Vec<SendRt>,
    /// Something sends into this insert: `sl`/`sr` collect it during the block.
    fed: bool,
    sl: Vec<f32>,
    sr: Vec<f32>,
    /// The insert's own input, delayed to line up with the slowest insert sending into it.
    in_dly: (Ring, Ring),
    /// The post-fader output (before the latency compensation) that sends and sidechains
    /// read; written in blocks where `want_post`.
    post_l: Vec<f32>,
    post_r: Vec<f32>,
    /// Some effect listens to this insert (`Graph::keys`).
    pub is_key: bool,
    /// `post_l`/`post_r` are needed this block.
    want_post: bool,
}

/// One send of an insert: the target's index, its level (smoothed across a block) and the
/// delay that lines it up with the target's other inputs.
pub struct SendRt {
    pub to: usize,
    pub to_id: Id,
    pub gain: f32,
    g_cur: f32,
    dly: (Ring, Ring),
}

impl SendRt {
    /// `delay`: frames (allocates; call off the audio thread).
    pub fn new(to: usize, to_id: Id, gain: f32, delay: usize) -> Self {
        Self { to, to_id, gain, g_cur: gain, dly: (Ring::new(delay), Ring::new(delay)) }
    }
}

impl InsertRt {
    pub fn new(id: Id, gain: f32, pan: f32, width: f32, on: bool, fx: Vec<FxSlot>, max_block: usize) -> Self {
        Self {
            id,
            gain,
            pan,
            width,
            w_cur: width,
            on,
            fx,
            g_cur: if on { gain } else { 0.0 },
            l: vec![0.0; max_block],
            r: vec![0.0; max_block],
            pdc_l: vec![],
            pdc_r: vec![],
            pdc_w: 0,
            pdc_on: true,
            dry_l: vec![0.0; max_block],
            dry_r: vec![0.0; max_block],
            quiet: 0,
            parked: false,
            idle_at: usize::MAX,
            idle: false,
            dirty: false,
            low_lat: false,
            level: 0,
            to_master: true,
            sends: vec![],
            fed: false,
            sl: vec![],
            sr: vec![],
            in_dly: (Ring::default(), Ring::default()),
            post_l: vec![0.0; max_block],
            post_r: vec![0.0; max_block],
            is_key: false,
            want_post: false,
        }
    }

    /// Wires the insert into the routing (allocates; call off the audio thread): its level,
    /// whether it goes to the master, its sends, whether anything sends into it, and the delay
    /// of its own input.
    pub fn with_routing(
        mut self,
        level: usize,
        to_master: bool,
        sends: Vec<SendRt>,
        fed: bool,
        input_delay: usize,
        max_block: usize,
    ) -> Self {
        self.level = level;
        self.to_master = to_master;
        self.sends = sends;
        self.fed = fed;
        if fed {
            self.sl = vec![0.0; max_block];
            self.sr = vec![0.0; max_block];
        }
        self.in_dly = (Ring::new(input_delay), Ring::new(input_delay));
        self
    }

    /// Before the chain: the own input delayed to its slowest source, plus what was sent in.
    fn take_sends(&mut self, n: usize) {
        // the input-delay ring re-emits what it held even after the input went silent: while
        // it is not empty (or a send fed us) the buffer is not a known zero
        self.dirty |= !self.in_dly.0.is_empty() || self.fed;
        self.in_dly.0.run(&mut self.l[..n]);
        self.in_dly.1.run(&mut self.r[..n]);
        if self.fed {
            for i in 0..n {
                self.l[i] += self.sl[i];
                self.r[i] += self.sr[i];
            }
            self.sl[..n].fill(0.0);
            self.sr[..n].fill(0.0);
        }
    }

    /// Delays this insert's output by `samples` (allocates; call off the audio thread).
    pub fn with_delay(mut self, samples: usize) -> Self {
        if samples > 0 {
            self.pdc_l = vec![0.0; samples];
            self.pdc_r = vec![0.0; samples];
        }
        self
    }
}

#[derive(Clone, Copy)]
pub struct TrackRt {
    pub insert: usize,
    pub gain: f32,
    pub on: bool,
}

pub struct Graph {
    pub inserts: Vec<InsertRt>,
    pub tracks: Vec<TrackRt>,
    track_bufs: Vec<(Vec<f32>, Vec<f32>)>,
    /// Which track buffers were written during the current block: they are zeroed before the
    /// next one, and while a buffer was not written it is known zeros (readers can skip it).
    track_dirty: Vec<bool>,
    /// Block length of the block just rendered: dirty buffers are cleared over exactly this
    /// range (a short block after a long one must not leave stale samples past its end).
    cleared_n: usize,
    /// Track index whose insert receives the live input when monitoring.
    pub monitor_track: Option<usize>,
    /// Pre-chain PDC line of the low-latency monitored insert (`pdc` frames, see `InsertRt::low_lat`).
    mon: (Ring, Ring),
    /// Insert index currently in low-latency monitoring.
    mon_ins: Option<usize>,
    /// Delays the metronome/count-in click by the playback latency, so it is heard with the music.
    click: Ring,
    /// The deepest routing level of a non-master insert (`crate::routing::Order::depth`).
    pub depth: usize,
    /// Per insert index: its post-fader output as a mono sidechain, filled right after its
    /// level is processed (empty for inserts nothing listens to).
    pub keys: Vec<Vec<f32>>,
}

impl Graph {
    pub fn new(inserts: Vec<InsertRt>, tracks: Vec<TrackRt>, monitor_track: Option<usize>, max_block: usize) -> Self {
        let track_bufs = tracks.iter().map(|_| (vec![0.0; max_block], vec![0.0; max_block])).collect();
        let track_dirty = vec![false; tracks.len()];
        let depth = inserts.iter().skip(1).map(|i| i.level).max().unwrap_or(0);
        Self {
            inserts,
            tracks,
            track_bufs,
            track_dirty,
            cleared_n: 0,
            monitor_track,
            mon: (Ring::default(), Ring::default()),
            mon_ins: None,
            click: Ring::default(),
            depth,
            keys: vec![],
        }
    }

    /// Allocates the sidechain buffers (call off the audio thread): `sources` = indices of
    /// inserts some effect listens to.
    pub fn with_keys(mut self, sources: &[usize], max_block: usize) -> Self {
        self.keys = (0..self.inserts.len()).map(|k| if sources.contains(&k) { vec![0.0; max_block] } else { vec![] }).collect();
        for &k in sources {
            if let Some(ins) = self.inserts.get_mut(k) {
                ins.is_key = true;
            }
        }
        self
    }

    /// Allocates the latency lines (call off the audio thread): `pdc` = the delay every
    /// non-master insert is compensated to, `master` = the master chain's latency.
    pub fn with_latency(mut self, pdc: usize, master: usize) -> Self {
        self.mon = (Ring::new(pdc), Ring::new(pdc));
        self.click = Ring::new(pdc + master);
        self
    }
}

/// A fixed delay line; an empty one passes audio through.
#[derive(Default)]
struct Ring {
    buf: Vec<f32>,
    w: usize,
}

impl Ring {
    fn new(len: usize) -> Self {
        Self { buf: vec![0.0; len], w: 0 }
    }
    fn run(&mut self, x: &mut [f32]) {
        let n = self.buf.len();
        if n == 0 {
            return;
        }
        for v in x {
            let w = self.w;
            *v = std::mem::replace(&mut self.buf[w], *v);
            self.w = if w + 1 == n { 0 } else { w + 1 };
        }
    }
    fn clear(&mut self) {
        self.buf.fill(0.0);
    }
    fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }
    /// Takes over what `old` still has to play (see [`carry_line`]).
    fn carry(&mut self, old: &mut Ring) {
        carry_line(&mut self.buf, &mut self.w, &mut old.buf, old.w);
    }
}

/// Moves the samples a delay line (`src`, next read at `src_w`) still has to play into a new
/// line `dst` (fresh, all zeros, write position `*dst_w` = 0). Same length: the buffers are
/// swapped (O(1)). Shorter: the newest samples are kept (the oldest are skipped). Longer: the
/// old samples come after a gap of the extra delay. Runs on the audio thread: no allocation.
fn carry_line(dst: &mut Vec<f32>, dst_w: &mut usize, src: &mut Vec<f32>, src_w: usize) {
    let (dn, d) = (dst.len(), src.len());
    if dn == 0 || d == 0 {
        return;
    }
    if dn == d {
        std::mem::swap(dst, src);
        *dst_w = src_w;
        return;
    }
    *dst_w = 0;
    if dn < d {
        let start = (src_w + d - dn) % d;
        let first = (d - start).min(dn);
        dst[..first].copy_from_slice(&src[start..start + first]);
        dst[first..].copy_from_slice(&src[..dn - first]);
    } else {
        let pad = dn - d;
        let first = d - src_w;
        dst[pad..pad + first].copy_from_slice(&src[src_w..]);
        dst[pad + first..].copy_from_slice(&src[..src_w]);
    }
}

/// Carries an insert's PDC lines over a graph swap. False when there was nothing to carry
/// (no line, a line known to hold only zeros, or the line was off for low-latency monitoring).
fn carry_pdc(new: &mut InsertRt, old: &mut InsertRt) -> bool {
    if new.pdc_l.is_empty() || old.pdc_l.is_empty() || old.low_lat || (old.parked && old.quiet >= old.idle_at) {
        return false;
    }
    let mut w = 0;
    carry_line(&mut new.pdc_l, &mut w, &mut old.pdc_l, old.pdc_w);
    carry_line(&mut new.pdc_r, &mut new.pdc_w, &mut old.pdc_r, old.pdc_w);
    true
}

/// Fader/pan/mute for everything, sent when only those changed.
pub struct MixState {
    pub inserts: Vec<(Id, f32, f32, f32, bool)>,
    /// Send levels: (from insert, to insert, gain).
    pub sends: Vec<(Id, Id, f32)>,
    pub tracks: Vec<(f32, bool)>,
    pub monitor_track: Option<usize>,
    /// Channel (gain, pan, on), in the timeline's channel order.
    pub chans: Vec<(f32, f32, bool)>,
}

// ------------------------------------------------------------------ timeline

pub enum ClipSrc {
    Pat(usize),
    Audio(Arc<Audio>),
    Auto(usize),
    /// A comp, resolved off-thread (shared by every clip that plays it).
    Comp(Arc<crate::comp::CompRt>),
}

/// A resolved automation target (indices into the graph built from the same project).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TargetRt {
    Param {
        fx: Id,
        idx: usize,
        min: f32,
        max: f32,
        log: bool,
    },
    /// EQ band field: 0 freq, 1 gain, 2 Q.
    Band {
        fx: Id,
        band: usize,
        field: u8,
    },
    Mix {
        fx: Id,
    },
    InsVol(usize),
    InsPan(usize),
    TrackVol(usize),
    /// Channel Rack channel (index into `Timeline::chans`): fader position, pan.
    ChanVol(usize),
    ChanPan(usize),
    /// A synth channel's patch parameter (`poly::params` index), glided by the synth.
    Synth {
        chan: Id,
        idx: usize,
        min: f32,
        max: f32,
        log: bool,
        choice: bool,
    },
    /// A hosted plugin parameter (`fx` is the effect id, `param_id` the
    /// plugin's own parameter id); the envelope value goes through as the
    /// plugin's normalized 0..1.
    PluginParam {
        fx: Id,
        param_id: u32,
    },
    /// Synkopa Instruments channel (index into `Timeline::chans`): release time, dynamics.
    KeysRelease(usize),
    KeysDynamics(usize),
    KeysKnob(usize, KeysKnob),
    /// Music Box channel (index into `Timeline::chans`): its knobs, see `crate::musicbox`.
    MbRing(usize),
    MbBrightness(usize),
    MbBody(usize),
    MbMechanical(usize),
    MbSpread(usize),
    MbRelease(usize),
    /// An audio clip (index into `Timeline::clips`; `usize::MAX` while it does not play).
    ClipGain(usize),
    ClipPan(usize),
}

pub struct AutoRt {
    pub target: TargetRt,
    pub env: crate::model::Automation,
}

/// One enabled MIDI controller binding and its current address in the graph.
pub struct CcMapRt {
    pub binding: crate::model::MidiMap,
    pub target: Option<TargetRt>,
    pub drive: Option<usize>,
}

/// Every automation clip that drives one target (indices into `Timeline::clips`, by start).
/// Between, before and after them the target still follows them (see `drive_value`).
pub struct Drive {
    pub target: TargetRt,
    pub clips: Vec<usize>,
}

pub struct ClipRt {
    pub id: Id,
    pub track: usize,
    pub start: f64,
    pub end: f64,
    pub offset: f64,
    /// Audio clips: seconds of the audio read per second of the clip (1, or a resampled
    /// stretch: then `offset` beats of the clip are `offset * rate` beats of the audio).
    pub rate: f64,
    pub gain: f32,
    pub pan: f32,
    pub fade_in: f32,
    pub fade_out: f32,
    /// Audio clips routed past their track: the insert index they play into.
    pub insert: Option<usize>,
    pub src: ClipSrc,
    /// `gain` (dB) and `pan` as the previous block played them: an automated change glides
    /// across the block instead of stepping (a zipper at every block edge).
    pub gain0: f32,
    pub pan0: f32,
}

/// A pattern note, ready to schedule: swing applied, channel resolved to an index.
#[derive(Clone)]
pub struct NoteRt {
    pub beat: f64,
    pub len: f64,
    /// A sampler's explicit trigger/held flag. Legacy notes and other instruments use release.
    pub sampler_trigger: Option<bool>,
    pub chan: usize,
    pub key: u8,
    pub vel: f32,
    /// The note's own pan (-1..=1), on top of the channel's. Sampler and Keys voices only.
    pub pan: f32,
    /// A slide note: it glides the channel's sounding notes to `key` over `len` (see
    /// [`crate::model::Note::slide`]) instead of starting a sound.
    pub slide: bool,
}

impl NoteRt {
    /// `duration` is the note's real sounding time in seconds — the caller integrates it
    /// over the note's (clipped) beat interval, so a tempo point inside a held note does
    /// not give the instrument the onset's tempo for the whole note.
    fn end(&self, duration: f32) -> NoteEnd {
        match self.sampler_trigger {
            Some(true) => NoteEnd::Natural,
            Some(false) => NoteEnd::Timed(duration),
            None => NoteEnd::Release(duration),
        }
    }
}

pub struct PatRt {
    pub id: Id,
    pub len: f64,
    /// The bar length in beats the pattern's bars use (the signature at its first clip;
    /// [`crate::model::BAR_BEATS`] standalone): where its metronome accents fall.
    pub bar: f64,
    /// Only the notes that start before `len` (later ones are kept in the project, hidden).
    pub notes: Vec<NoteRt>,
    /// Insert index of the track of the first clip that plays this pattern (where auditions
    /// of track-routed channels go while no pattern loops; the loop itself skips it).
    pub home: Option<usize>,
}

/// A sampler channel's settings, resolved for the audio thread (see `SamplerState`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SmpRt {
    /// The part that plays, as fractions of the file.
    pub start: f32,
    pub end: f32,
    pub reverse: bool,
    /// Playback-rate factor of the transpose and fine tune.
    pub rate: f64,
    /// Level of "normalise" (1 when off).
    pub gain: f32,
    /// The volume envelope: on/off, stage times in seconds, the sustain level and each curved
    /// segment's bend factor (see [`crate::synth::bend`]).
    pub env: bool,
    pub delay: f32,
    pub attack: f32,
    pub hold: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
    pub attack_bend: f32,
    pub decay_bend: f32,
    pub release_bend: f32,
    pub cut: u8,
    pub fade_in: f64,
    pub fade_out: f64,
}

impl Default for SmpRt {
    fn default() -> Self {
        Self::new(&SamplerState::default(), None)
    }
}

impl SmpRt {
    /// `peak_db`: the file's peak, for "normalise".
    pub fn new(s: &SamplerState, peak_db: Option<f32>) -> Self {
        let gain = match peak_db {
            Some(pk) if s.norm && pk.is_finite() => crate::dsp::db_to_gain(-0.3 - pk),
            _ => 1.0,
        };
        Self {
            start: s.start.clamp(0.0, 1.0),
            end: s.end.clamp(0.0, 1.0),
            reverse: s.reverse,
            rate: 2f64.powf((s.semi as f64 + s.fine as f64 / 100.0) / 12.0),
            gain,
            env: s.env,
            delay: s.delay.max(0.0) / 1000.0,
            attack: s.attack.max(0.0) / 1000.0,
            hold: s.hold.max(0.0) / 1000.0,
            decay: s.decay.max(0.0) / 1000.0,
            sustain: s.sustain.clamp(0.0, 1.0),
            release: s.release.max(1.0) / 1000.0,
            // a rising attack bows up with a factor below 1, a falling decay or release above it
            attack_bend: crate::synth::bend(-s.attack_tension),
            decay_bend: crate::synth::bend(s.decay_tension),
            release_bend: crate::synth::bend(s.release_tension),
            cut: s.cut,
            fade_in: s.fade_in_ms.clamp(0.0, SamplerState::FADE_MS.1) as f64 / 1000.0,
            fade_out: s.fade_out_ms.clamp(0.0, SamplerState::FADE_MS.1) as f64 / 1000.0,
        }
    }
}

/// A Synkopa Instruments knob an automation drives (besides release and dynamics).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeysKnob {
    Attack,
    Tone,
    Width,
    Tune,
    Noise,
}

/// A Keys channel's attack, tone, width, tune and noise as the voices use them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KeysKnobs {
    /// Seconds of fade-in at least.
    pub attack: f32,
    /// Gain of the highs over the tone shelf (1 = flat).
    pub tone: f32,
    /// Side level, 0 (mono) .. 1.5.
    pub width: f32,
    /// Playback rate factor of the fine tune.
    pub tune: f64,
    /// Gain of the key-release noises.
    pub noise: f32,
}

impl Default for KeysKnobs {
    fn default() -> Self {
        Self::from_state(&crate::model::KeysState::default())
    }
}

impl KeysKnobs {
    pub fn from_state(k: &crate::model::KeysState) -> Self {
        Self {
            attack: k.attack / 1000.0,
            tone: tone_gain(k.tone),
            width: k.width / 100.0,
            tune: 2f64.powf(k.tune as f64 / 1200.0),
            noise: k.noise / 100.0,
        }
    }

    /// Sets `k` from an automation's normalized 0..1 value.
    pub fn set(&mut self, k: KeysKnob, v: f32) {
        use crate::keys::{NOISE, TONE, TUNE, WIDTH};
        let lin = |(lo, hi, _): (f32, f32, f32)| lo + (hi - lo) * v.clamp(0.0, 1.0);
        match k {
            // logarithmic over 1 ms .. max, the bottom of the travel is none
            KeysKnob::Attack => self.attack = if v <= 0.0 { 0.0 } else { attack_ms(v) / 1000.0 },
            KeysKnob::Tone => self.tone = tone_gain(lin(TONE)),
            KeysKnob::Width => self.width = lin(WIDTH) / 100.0,
            KeysKnob::Tune => self.tune = 2f64.powf(lin(TUNE) as f64 / 1200.0),
            KeysKnob::Noise => self.noise = lin(NOISE) / 100.0,
        }
    }

    fn carry(&mut self, o: &Self, k: KeysKnob) {
        match k {
            KeysKnob::Attack => self.attack = o.attack,
            KeysKnob::Tone => self.tone = o.tone,
            KeysKnob::Width => self.width = o.width,
            KeysKnob::Tune => self.tune = o.tune,
            KeysKnob::Noise => self.noise = o.noise,
        }
    }
}

/// The attack knob's travel 0..1 in ms: logarithmic from 1 ms to the maximum.
pub fn attack_ms(v: f32) -> f32 {
    let hi = crate::keys::ATTACK_MS.1;
    hi.powf(v.clamp(0.0, 1.0))
}

/// Gain of the highs for a tone of −100..100.
pub fn tone_gain(tone: f32) -> f32 {
    10f32.powf(tone / 100.0 * crate::keys::TONE_DB / 20.0)
}

/// A Channel Rack channel, resolved for the audio thread.
pub struct ChanRt {
    pub id: Id,
    pub kind: VoiceKind,
    /// Sampler channels: the audio (`None` when the file is missing: the channel is silent)
    /// and how it is played.
    pub sample: Option<Arc<Audio>>,
    pub smp: SmpRt,
    /// Slice mode: where each slice starts (fractions of the file, increasing), see
    /// `ChannelSrc::Sample::slices`. `None` = the sampler plays its region by pitch.
    pub slices: Option<Arc<[f32]>>,
    /// Synkopa Instruments channels: the piano (`None` until it is loaded: the channel is silent),
    /// the release time in seconds and the velocity → level amount 0..1.
    pub keys: Option<Arc<crate::keys::KeysBank>>,
    pub keys_release: f32,
    /// The channel's articulation (keyswitch key), when it chose one.
    pub keys_sw: Option<u8>,
    /// Without one: the instrument's auto articulation by note length, if it has one.
    pub keys_auto: Option<crate::keys::AutoArticulation>,
    pub keys_dynamics: f32,
    /// The rest of a Keys channel's knobs, in the units the voices use.
    pub keys_knobs: KeysKnobs,
    /// A fretted instrument's open strings (`crate::keys::InstrumentInfo::strings`), empty else.
    pub keys_strings: &'static [u8],
    /// Music Box channels: the knobs (see `crate::musicbox`; the release in seconds, the
    /// rest normalized 0..1).
    pub mb_ring: f32,
    pub mb_brightness: f32,
    pub mb_body: f32,
    pub mb_mechanical: f32,
    pub mb_spread: f32,
    pub mb_release: f32,
    pub root: u8,
    /// Channel gain (1 at unity), pan −1..1, and audible (mute/solo).
    pub gain: f32,
    pub pan: f32,
    /// Gain and pan as the previous block played them (voices glide from these to `gain`/`pan`).
    pub gain0: f32,
    pub pan0: f32,
    pub on: bool,
    /// Insert index the channel plays into; `None` = the clip's track.
    pub insert: Option<usize>,
    /// Insert of the track that plays a pattern with this channel's notes (where the song
    /// hears it), if any.
    pub heard: Option<usize>,
    /// Where auditions go when nothing else decides: `insert`, else the insert of a track
    /// that plays a pattern with this channel's notes, else the master.
    pub home: usize,
}

pub struct Timeline {
    pub bpm: f64,
    /// The compiled tempo map (constant when the project has no points): beats ↔ seconds.
    pub(crate) tempo: crate::engine::tempo::TempoMap,
    /// The compiled signature map (4/4 when the project has no points): where bars fall.
    pub(crate) sig: crate::model::SigMap,
    pub clips: Vec<ClipRt>,
    pub pats: Vec<PatRt>,
    pub chans: Vec<ChanRt>,
    pub autos: Vec<AutoRt>,
    /// The automated targets, each with its clips.
    pub drives: Vec<Drive>,
    /// The learned MIDI CC bindings (one per CC number), resolved against this graph.
    pub ccs: Vec<CcMapRt>,
    pub loop_range: Option<(f64, f64)>,
    pub song_end: f64,
}

pub struct Preview {
    pub audio: Arc<Audio>,
    pub pos: f64,
    pub end: f64,
    pub gain: f32,
    pub fade_in: f64,
    pub fade_out: f64,
    pub start: f64,
    /// Read speed: 1 = the audio's own pitch; 2 = an octave up (the sample editor's keyboard).
    pub rate: f64,
    /// Synth preset previews have no waveform UI and stop when the transport starts.
    pub preset: bool,
}

impl Preview {
    fn shorten_to_fade(&mut self) {
        let sr = self.audio.sr as f64;
        let remaining = (self.end - self.pos) / sr;
        if self.fade_out > 0.0 {
            self.gain *= (remaining / self.fade_out).min(1.0) as f32;
        }
        self.fade_out = remaining.min(0.005 * self.rate);
        self.end = self.pos + self.fade_out * sr;
    }

    fn mix(&mut self, l: &mut [f32], r: &mut [f32], sr: f32) {
        let source_sr = self.audio.sr as f64;
        let rate = self.rate * source_sr / sr as f64;
        for (l, r) in l.iter_mut().zip(r) {
            if self.pos >= self.end {
                break;
            }
            let t = (self.pos - self.start) / source_sr;
            let left = (self.end - self.pos) / source_sr;
            let mut env = self.gain as f64;
            if self.fade_in > 0.0 && t < self.fade_in {
                env *= t / self.fade_in;
            }
            if self.fade_out > 0.0 && left < self.fade_out {
                env *= left / self.fade_out;
            }
            let (a, b) = self.audio.sample(self.pos);
            *l += a * env as f32;
            *r += b * env as f32;
            self.pos += rate;
        }
    }
}

// ------------------------------------------------------------------ messages

// `Params` is large on purpose: a parameter move is a fixed-size message the audio thread
// reads in place. Boxing it (what the lint suggests) would free memory on the audio thread.
#[allow(clippy::large_enum_variant)]
pub enum Cmd {
    Graph(Box<Graph>),
    Timeline(Box<Timeline>),
    Mix(Box<MixState>),
    Params {
        fx: Id,
        params: Option<ParamBlock>,
        mix: f32,
    },
    /// Variable-size data for one effect (Warp's maps), built off the audio thread.
    FxData {
        fx: Id,
        data: crate::processor::FxData,
    },
    /// `rec_loop`: record in passes over the loop range (one take per pass).
    Play {
        from: f64,
        count_in: f64,
        rec: bool,
        rec_loop: bool,
    },
    /// Ends the take at this transport position, then captures its delayed input.
    EndTake {
        stop: bool,
        fallback_skip: usize,
        pdc: usize,
    },
    /// Start another offline loop pass while keeping voices and effects running.
    LoopTo(f64),
    /// Starts capturing input at the current beat while playing. `rec_loop`: wrap at the
    /// loop end in passes (one take per pass), like loop recording.
    PunchIn {
        rec_loop: bool,
    },
    Stop,
    /// Panic (a second Stop): everything still ringing is cut — voices, the built-in effects'
    /// tails, latency lines, the preview — with a short ramp so the cut does not click.
    Silence,
    Flags {
        metro: bool,
        monitor: bool,
    },
    Watch {
        ids: [Id; WATCH_SLOTS],
        n: u8,
    },
    Preview(Option<Box<Preview>>),
    /// Play one note of a channel now (step clicks, the piano-roll keyboard). `pattern`
    /// decides where a track-routed channel is heard (that pattern's track).
    Audition {
        chan: Id,
        key: u8,
        vel: f32,
        len: f32,
        pattern: Option<Id>,
    },
    /// Loop one pattern on its own (`None` stops), from `from` beats into it, within `range`
    /// (beats; `None` = the whole pattern). Exclusive with the song transport. `gen`: the
    /// loop's generation — the audio thread publishes it once this command runs, so a
    /// pattern-recorder armed before the switch knows when its loop is live.
    PatPlay {
        id: Option<Id>,
        from: f64,
        range: Option<(f64, f64)>,
        gen: u64,
    },
    /// The pattern loop's range changed while it plays (`None` = the whole pattern): the
    /// position stays, or goes to the range's start when it falls outside it. `gen` as in
    /// [`Cmd::PatPlay`].
    PatRange(Option<(f64, f64)>, u64),
    /// Live MIDI key down/up on a channel. It plays where the song plays the channel (its own
    /// insert, else the track of its pattern); `ins` (the armed track's insert) only for a
    /// channel the song does not play yet, else the master.
    MidiNote {
        chan: Id,
        key: u8,
        vel: f32,
        on: bool,
        ins: Option<usize>,
    },
    /// Live MIDI sustain pedal.
    MidiSustain(bool),
    /// Live MIDI pitch bend in semitones.
    MidiBend(f32),
    /// Release every live note and the pedal.
    MidiOff,
    /// Live MIDI mod wheel (CC 1), 0..1.
    MidiMod(f32),
    /// Live MIDI controller change on a learned CC number, raw 7-bit value.
    MidiCc {
        cc: u8,
        val: u8,
    },
    /// The learn flow arms a binding's pickup anchor: the parameter's normalized value
    /// when it was learned (the UI reads the project; the audio thread never inverts a
    /// parameter law). Kept per CC number and consumed by the binding's first CC event.
    CcArm {
        cc: u8,
        anchor: f32,
    },
    /// Another project replaced this one: every binding's pickup starts over (no glide or
    /// pending anchor of the old one survives; all wait for a new anchor), whatever CC it
    /// rides on — the same number may drive another parameter now.
    CcReset,
    /// A manual edit superseded the controller. Pick up again at the edited value.
    CcManual {
        cc: u8,
        value: f32,
    },
    /// A synth channel's instance, made off the audio thread (replaces one of the same channel).
    SynthAdd(Box<SynthInst>),
    /// New parameter values of a synth channel.
    SynthPatch {
        chan: Id,
        patch: Box<Patch>,
    },
    /// A synth channel is gone.
    SynthRemove(Id),
    /// A plugin-instrument channel's instance, made off the audio thread (replaces one of the
    /// same channel).
    PlugAdd(Box<PlugInst>),
    /// A plugin-instrument channel is gone (or its plugin changed).
    PlugRemove(Id),
}

pub enum Garbage {
    Graph(Box<Graph>),
    Timeline(Box<Timeline>),
    Mix(Box<MixState>),
    Preview(Box<Preview>),
    Synth(Box<SynthInst>),
    Plug(Box<PlugInst>),
    Patch(Box<Patch>),
    FxData(crate::processor::FxData),
}

pub struct Taps {
    /// mono (L+R)/2 into each watched effect
    pub input: Vec<rtrb::Producer<f32>>,
    /// interleaved L, R out of each watched effect
    pub output: Vec<rtrb::Producer<f32>>,
}

// ------------------------------------------------------------------ the engine

pub struct Rt {
    sr: f32,
    max_block: usize,
    cmds: rtrb::Consumer<Cmd>,
    garbage: rtrb::Producer<Garbage>,
    shared: Arc<Shared>,
    graph: Box<Graph>,
    timeline: Box<Timeline>,
    voices: VoicePool,
    /// Synth channel instances.
    synths: SynthBank,
    /// Plugin-instrument channel instances.
    plugs: PlugBank,
    click: Vec<f32>,
    tmp_l: Vec<f32>,
    tmp_r: Vec<f32>,
    comp_l: Vec<f32>,
    comp_r: Vec<f32>,
    playing: bool,
    beat: f64,
    rec: bool,
    rec_loop: bool,
    rec_start: f64,
    rec_drain: usize,
    count_end: f64,
    /// Where this playback run began (count-in included) and the loop it last wrapped
    /// around: the heard position is clamped to / wrapped by them.
    run_start: f64,
    wrapped: Option<(f64, f64)>,
    metro: bool,
    monitor: bool,
    watch: [Id; WATCH_SLOTS],
    watch_n: usize,
    taps: Taps,
    record: rtrb::Producer<f32>,
    preview: Option<Box<Preview>>,
    preview_tail: Option<Box<Preview>>,
    /// Pattern loop preview: pattern id, beats into it and the part of it that loops.
    pat_play: Option<Id>,
    pat_beat: f64,
    pat_range: Option<(f64, f64)>,
    /// Skip effect chains that are silent past their tails (see [`gate`]).
    skip_silent: bool,
    /// Live MIDI events (see `Engine::midi_event`).
    midi: Option<rtrb::Consumer<Cmd>>,
    /// Worker threads for the synth instances and insert chains (`None` = this thread only).
    pool: Option<crate::pool::RtPool>,
    /// Instant start (live streams, see [`Rt::set_instant_start`]): the share of a callback
    /// period the audio thread may fill while pre-rolling, `None` = off (offline renders
    /// drop the latency themselves).
    instant: Option<f32>,
    /// Frames still to render muted before the music at the start position is heard: the
    /// playback latency at the last Play, rendered ahead of the device clock (pre-roll).
    preroll: usize,
    /// Seconds one frame of pre-roll took at most (budget estimate), 0 = not measured yet.
    pre_cost: f64,
    /// Scratch output of pre-roll blocks.
    pre_l: Vec<f32>,
    pre_r: Vec<f32>,
    /// Declick of a transport jump: the last frame heard before it ramps to zero over
    /// [`DECLICK_S`] while the new music fades in.
    last: (f32, f32),
    dc: (f32, f32),
    dc_pos: usize,
    fade_pos: usize,
    /// Mix assistant: per insert index, its post-fader mono output while playing
    /// (`crate::masking`); empty = not listening.
    mask_taps: Vec<rtrb::Producer<f32>>,
    /// Pickup/glide state of every CC number (see [`CcState`]); re-armed when the
    /// timeline swaps so a fresh binding anchors at the parameter's true position.
    cc_state: Vec<CcState>,
    /// The learn flow's pending anchor per CC number (the parameter's normalized value
    /// when that binding was learned): consumed by the binding's first CC event. One slot
    /// per CC, so learning a second parameter never drops the first anchor.
    cc_arms: Vec<Option<f32>>,
}

/// Pickup/glide state of one CC number. `glide` is the normalized value this map last
/// drove (the anchor FL-style pickup compares against), `target` where the glide heads.
#[derive(Clone)]
struct CcState {
    seen: bool,
    picked: bool,
    last_raw: u8,
    glide: f32,
    target: f32,
    active: bool,
    /// True while the binding has no anchor: it engages no controller move. Every binding
    /// starts here (a learn, a project load, a rebuilt stream, a replacement) and its
    /// anchor's arrival — the UI's `CcArm` — is what makes it pick up.
    inert: bool,
}

impl Default for CcState {
    fn default() -> Self {
        Self { seen: false, picked: false, last_raw: 0, glide: 0.5, target: 0.5, active: false, inert: true }
    }
}

/// Back to waiting for an anchor: no glide writes, no pickup, no controller move engages.
/// For a binding that changed, and for every binding when another project replaces this
/// one — the project's load path arms what it holds. `glide` stays: it is the value the
/// binding last drove.
fn rearm(st: &mut CcState) {
    st.picked = false;
    st.seen = false;
    st.last_raw = 0;
    st.active = false;
    st.inert = true;
    st.target = st.glide;
}

/// Declick ramp of a transport jump while sound is coming out.
const DECLICK_S: f32 = 0.003;

impl Rt {
    pub fn new(
        sr: f32,
        max_block: usize,
        cmds: rtrb::Consumer<Cmd>,
        garbage: rtrb::Producer<Garbage>,
        shared: Arc<Shared>,
        taps: Taps,
        record: rtrb::Producer<f32>,
    ) -> Self {
        shared.sample_rate.store(sr as u32, Relaxed);
        Self {
            sr,
            max_block,
            cmds,
            garbage,
            shared,
            graph: Box::new(Graph::new(vec![], vec![], None, max_block)),
            timeline: Box::new(Timeline {
                bpm: 120.0,
                tempo: crate::engine::tempo::TempoMap::constant(120.0),
                sig: crate::model::SigMap::constant(),
                clips: vec![],
                pats: vec![],
                chans: vec![],
                autos: vec![],
                drives: vec![],
                ccs: vec![],
                loop_range: None,
                song_end: 4.0,
            }),
            voices: VoicePool::new(sr),
            synths: SynthBank::default(),
            plugs: PlugBank::default(),
            click: vec![0.0; max_block],
            tmp_l: vec![0.0; max_block],
            tmp_r: vec![0.0; max_block],
            comp_l: vec![0.0; max_block],
            comp_r: vec![0.0; max_block],
            cc_state: vec![CcState::default(); 128],
            cc_arms: vec![None; 128],
            playing: false,
            beat: 0.0,
            rec: false,
            rec_loop: false,
            rec_start: 0.0,
            rec_drain: 0,
            count_end: f64::NEG_INFINITY,
            run_start: 0.0,
            wrapped: None,
            metro: false,
            monitor: false,
            watch: [u64::MAX; WATCH_SLOTS],
            watch_n: 0,
            taps,
            record,
            preview: None,
            preview_tail: None,
            pat_play: None,
            pat_beat: 0.0,
            pat_range: None,
            skip_silent: true,
            midi: None,
            pool: None,
            instant: None,
            preroll: 0,
            pre_cost: 0.0,
            pre_l: vec![0.0; max_block],
            pre_r: vec![0.0; max_block],
            last: (0.0, 0.0),
            dc: (0.0, 0.0),
            dc_pos: usize::MAX,
            fade_pos: usize::MAX,
            mask_taps: vec![],
        }
    }

    /// Instant start for a live stream: after Play (a start, a seek, a jump of the start
    /// marker) the playback latency (plugin delay compensation: up to seconds with a
    /// look-ahead Rider) is rendered muted ahead of the device clock, as fast as the
    /// callback deadline allows, so the music at the start position is heard at once
    /// instead of after the latency, still on the timeline. `budget` is the share of each
    /// callback period the audio thread may spend in total while pre-rolling (its own
    /// frames included); `f32::INFINITY` renders the whole pre-roll in the first callback
    /// (tests). `None` (the default, offline renders) keeps silence for the latency.
    ///
    /// Bound: with a mix costing `c` of real time, a pre-roll of `L` seconds is heard after
    /// about `L · c / budget` seconds, plus at most one callback.
    pub fn set_instant_start(&mut self, budget: Option<f32>) {
        self.instant = budget;
    }

    /// Frames of the latency still being pre-rolled (0 = the music is heard).
    pub fn preroll(&self) -> usize {
        self.preroll
    }

    /// Starts the pre-roll at a transport jump. Not while recording: a take's alignment
    /// assumes the delayed start (`RecBuf::skip` drops the playback latency).
    /// Moves every automated target to its value at the playhead at once (no glide from the
    /// previous value). Allocation-free.
    fn settle_automation(&mut self) {
        apply_automation(&mut self.timeline, &mut self.graph, &mut self.synths, self.beat);
        for c in self.timeline.chans.iter_mut() {
            c.gain0 = c.gain;
            c.pan0 = c.pan;
        }
        for c in self.timeline.clips.iter_mut() {
            c.gain0 = c.gain;
            c.pan0 = c.pan;
        }
    }

    /// One controller change on a (hopefully learned) CC number: FL-style pickup — the
    /// controller only takes the parameter over once its own position crosses the value the
    /// parameter sits at, so linking never jumps the mix. Allocation-free.
    fn cc_event(&mut self, cc: u8, val: u8) {
        let Some(m) = self.timeline.ccs.iter().find(|m| m.binding.cc == cc && m.target.is_some()).map(|m| &m.binding) else {
            return;
        };
        let pos = m.min + (m.max - m.min) * (val as f32 / 127.0);
        let st = &mut self.cc_state[cc as usize];
        // the UI's anchor: the binding starts from the parameter's real position (read at
        // learn or load time), and this first event wakes it up. An anchor that arrives
        // LATE (a hosted plugin's value was still being fetched) re-arms an unpicked
        // binding — the next step re-records the direction against the true position
        if !st.picked {
            if let Some(anchor) = self.cc_arms[cc as usize].take() {
                st.inert = false;
                if st.glide != anchor {
                    st.glide = anchor;
                    st.target = st.glide;
                    st.seen = false;
                    st.last_raw = 0;
                }
            }
        }
        // no anchor yet: nothing engages. Until the UI says where the parameter sits, a
        // crossing of a guessed default would move it — the window between a project landing
        // and its bindings being armed (or a rebuilt stream) is closed here, on the audio
        // thread, whatever order the messages arrive in
        if st.inert {
            return;
        }
        if !st.seen {
            st.seen = true;
            st.last_raw = val;
            return;
        }
        let d = val as i16 - st.last_raw as i16;
        let old = m.min + (m.max - m.min) * (st.last_raw as f32 / 127.0);
        st.last_raw = val;
        if !st.picked {
            // the controller takes over when this step swept across the parameter's value
            // (a knob sitting below moving further down refuses; only a genuine crossing
            // engages — a repeated value engages nothing, or a far knob position would
            // drag the parameter over without ever crossing it)
            let pass = (d > 0 && old <= st.glide && pos >= st.glide) || (d < 0 && old >= st.glide && pos <= st.glide);
            if !pass {
                return;
            }
            st.picked = true;
        }
        st.target = pos;
        st.active = true;
    }

    /// Keep pickup and glide for the same project binding even when its graph index moves.
    fn retain_cc_state(&mut self, next: &Timeline) {
        for old in &self.timeline.ccs {
            if !next.ccs.iter().any(|new| new.binding == old.binding) {
                let cc = old.binding.cc as usize;
                self.cc_state[cc] = CcState::default();
                self.cc_arms[cc] = None;
            }
        }
    }

    fn jump(&mut self) {
        if self.instant.is_none() || self.rec {
            return;
        }
        self.preroll = self.graph.click.buf.len();
        if self.last.0.abs() > 1e-6 || self.last.1.abs() > 1e-6 {
            // sound was coming out: ramp it away and fade the new music in
            self.dc = self.last;
            self.dc_pos = 0;
            self.fade_pos = 0;
        }
    }

    /// Lets this Rt spread each block's synth instances and insert chains over `n` threads
    /// (the audio thread and `n - 1` workers; 0 or 1 = the audio thread only), live and
    /// offline alike. Spawns threads: call it before the Rt goes to the audio thread. The
    /// output is identical to the single-threaded one.
    pub fn set_workers(&mut self, n: usize) {
        self.pool = (n > 1).then(|| crate::pool::RtPool::new(n - 1));
    }

    /// Threads besides the audio thread that process this Rt's blocks.
    pub fn workers(&self) -> usize {
        self.pool.as_ref().map_or(0, |p| p.workers())
    }

    /// The ring live keyboard events arrive on, drained together with the command ring.
    /// The mix assistant's taps, one per insert index (master first; its tap stays unused).
    /// Call before the stream starts (off the audio thread).
    pub fn set_mask_taps(&mut self, taps: Vec<rtrb::Producer<f32>>) {
        self.mask_taps = taps;
    }

    pub fn set_midi_ring(&mut self, ring: rtrb::Consumer<Cmd>) {
        self.midi = Some(ring);
    }

    /// Inserts whose chain is parked right now (silent past its tails).
    pub fn parked_inserts(&self) -> usize {
        self.graph.inserts.iter().filter(|i| i.parked).count()
    }

    /// Turns silence skipping on (the default) or off. Output is the same either way (to
    /// well below -120 dB); off is for A/B tests.
    pub fn set_skip_silent(&mut self, on: bool) {
        self.skip_silent = on;
    }

    pub fn sample_rate(&self) -> f32 {
        self.sr
    }
    pub fn max_block(&self) -> usize {
        self.max_block
    }

    fn trash(&mut self, g: Garbage) {
        // The ring is sized generously; if it is ever full we leak rather than free here.
        if let Err(rtrb::PushError::Full(g)) = self.garbage.push(g) {
            std::mem::forget(g);
        }
    }

    fn drain(&mut self) {
        while let Ok(cmd) = self.cmds.pop() {
            self.apply(cmd);
        }
        // live keyboard events arrive on their own ring (the UI side never waits for a lock)
        if let Some(mut ring) = self.midi.take() {
            while let Ok(cmd) = ring.pop() {
                self.apply(cmd);
            }
            self.midi = Some(ring);
        }
    }

    fn apply(&mut self, cmd: Cmd) {
        {
            match cmd {
                Cmd::Graph(mut g) => {
                    // carry running processors (and their tails) over by effect id
                    for ins in g.inserts.iter_mut() {
                        // silence bookkeeping follows the processors that are carried over;
                        // an insert made only of fresh processors starts settled
                        let (mut carried, mut quiet, mut parked) = (false, usize::MAX, true);
                        for slot in ins.fx.iter_mut() {
                            let found = self.graph.inserts.iter_mut().find_map(|i| {
                                let st = (i.quiet, i.parked);
                                i.fx.iter_mut().find(|s| s.id == slot.id).map(|s| (st, s))
                            });
                            if let Some((st, old)) = found {
                                let mut took = false;
                                if slot.proc.is_none() {
                                    // "take the running processor with this id" — but a kind
                                    // change under the same id is a different effect: the fresh
                                    // one must play (a carried Comp would process a Fet slot)
                                    if old.kind == slot.kind {
                                        slot.proc = old.proc.take();
                                        slot.fade = old.fade;
                                        slot.dly_fade = if slot.bypass { old.dly_fade } else { 1.0 };
                                        took = true;
                                    }
                                } else if old.kind == slot.kind && old.proc.is_some() {
                                    // a same-kind rebuild (a bypass flip, new params) keeps the
                                    // running processor: its tail must not die at the swap. The
                                    // fresh one now sits in `old`, freed off-thread with the old
                                    // graph (trashed below). A different kind (comp ↔ FET) keeps
                                    // the fresh one.
                                    std::mem::swap(&mut slot.proc, &mut old.proc);
                                    slot.fade = old.fade;
                                    slot.dly_fade = if slot.bypass { old.dly_fade } else { 1.0 };
                                    took = true;
                                }
                                if old.dly_l.len() == slot.dly_l.len() {
                                    std::mem::swap(&mut slot.dly_l, &mut old.dly_l);
                                    std::mem::swap(&mut slot.dly_r, &mut old.dly_r);
                                    slot.dly_w = old.dly_w;
                                    took = took || !slot.dly_l.is_empty();
                                } else if slot.bypass
                                    && (slot.fade > 0.0 || slot.dly_fade > 0.0)
                                    && slot.dly_l.is_empty()
                                    && !old.dly_l.is_empty()
                                {
                                    // a bypass ramp-out (or its release) with the wet still carried
                                    // on: it stays late by the plugin's latency, so the dry path must
                                    // stay delayed with it until the handoff is done — the rebuilt
                                    // slot says 0 (a bypassed effect delays nothing once it is over)
                                    std::mem::swap(&mut slot.dly_l, &mut old.dly_l);
                                    std::mem::swap(&mut slot.dly_r, &mut old.dly_r);
                                    slot.dly_w = old.dly_w;
                                    took = true;
                                }
                                if took {
                                    carried = true;
                                    quiet = quiet.min(st.0);
                                    parked &= st.1;
                                }
                            }
                            if let (Some(p), Some(pb)) = (slot.proc.as_mut(), slot.params.as_ref()) {
                                p.set_params(pb);
                            }
                        }
                        // the audio in flight in the PDC line goes on playing: rebuilding the graph
                        // (an effect added or bypassed anywhere) must not drop up to the whole
                        // compensation delay (seconds with a long look-ahead Rider) on every insert
                        let mut pdc_carried = false;
                        // stopped, a new line starts out of the path (see `InsertRt::pdc_on`)
                        ins.pdc_on = self.playing || self.pat_play.is_some() || self.instant.is_none();
                        if let Some(old) = self.graph.inserts.iter_mut().find(|i| i.id == ins.id) {
                            ins.g_cur = old.g_cur;
                            pdc_carried = carry_pdc(ins, old);
                            // a send that stays keeps its level ramp and what is in flight in its delay
                            for s in ins.sends.iter_mut() {
                                if let Some(o) = old.sends.iter_mut().find(|o| o.to_id == s.to_id) {
                                    s.g_cur = o.g_cur;
                                    s.dly.0.carry(&mut o.dly.0);
                                    s.dly.1.carry(&mut o.dly.1);
                                }
                            }
                            ins.in_dly.0.carry(&mut old.in_dly.0);
                            ins.in_dly.1.carry(&mut old.in_dly.1);
                        }
                        (ins.quiet, ins.parked) = if carried { (quiet, parked) } else { (usize::MAX / 2, true) };
                        // a parked chain is idle once its PDC line has played out (at once if it is empty)
                        ins.idle_at = if pdc_carried { ins.quiet.saturating_add(ins.pdc_l.len()) } else { 0 };
                    }
                    g.click.carry(&mut self.graph.click);
                    let old = std::mem::replace(&mut self.graph, g);
                    self.trash(Garbage::Graph(old));
                }
                Cmd::Timeline(mut t) => {
                    self.voices.remap(&t.chans);
                    carry_automated(&mut t, &self.timeline);
                    self.retain_cc_state(&t);
                    let old = std::mem::replace(&mut self.timeline, t);
                    self.trash(Garbage::Timeline(old));
                }
                Cmd::Mix(m) => {
                    for (id, gain, pan, width, on) in m.inserts.iter().copied() {
                        if let Some(i) = self.graph.inserts.iter_mut().find(|i| i.id == id) {
                            i.gain = gain;
                            i.pan = pan;
                            i.width = width;
                            i.on = on;
                        }
                    }
                    for &(from, to, gain) in &m.sends {
                        if let Some(s) =
                            self.graph.inserts.iter_mut().find(|i| i.id == from).and_then(|i| i.sends.iter_mut().find(|s| s.to_id == to))
                        {
                            s.gain = gain;
                        }
                    }
                    for (t, &(gain, on)) in self.graph.tracks.iter_mut().zip(m.tracks.iter()) {
                        t.gain = gain;
                        t.on = on;
                    }
                    self.graph.monitor_track = m.monitor_track;
                    if m.chans.len() == self.timeline.chans.len() {
                        for (c, &(gain, pan, on)) in self.timeline.chans.iter_mut().zip(m.chans.iter()) {
                            c.gain = gain;
                            c.pan = pan;
                            c.on = on;
                        }
                    }
                    self.trash(Garbage::Mix(m));
                }
                Cmd::Params { fx, params, mix } => {
                    if let Some(s) = self.graph.inserts.iter_mut().flat_map(|i| i.fx.iter_mut()).find(|s| s.id == fx) {
                        s.mix = mix;
                        if let Some(params) = params {
                            s.params = Some(params);
                            if let Some(p) = s.proc.as_mut() {
                                p.set_params(&params);
                            }
                        }
                    }
                }
                Cmd::FxData { fx, data } => {
                    let back = match self
                        .graph
                        .inserts
                        .iter_mut()
                        .flat_map(|i| i.fx.iter_mut())
                        .find(|s| s.id == fx)
                        .and_then(|s| s.proc.as_mut())
                    {
                        Some(p) => p.swap_data(data),
                        None => Some(data),
                    };
                    if let Some(old) = back {
                        self.trash(Garbage::FxData(old));
                    }
                }
                Cmd::Play { from, count_in, rec, rec_loop } => {
                    self.stop_preset_preview();
                    self.rec_drain = 0;
                    self.voices.clear();
                    self.synths.stop_all();
                    self.plugs.stop_all();
                    // the song and the pattern preview are exclusive (FL's SONG / PAT)
                    self.set_pat_play(None);
                    self.beat = from - count_in;
                    self.count_end = if count_in > 0.0 { from } else { f64::NEG_INFINITY };
                    self.run_start = self.beat;
                    self.wrapped = None;
                    self.rec = rec;
                    self.rec_loop = rec && rec_loop;
                    self.rec_start = from;
                    if rec {
                        self.shared.set_rec_start(from);
                    }
                    self.playing = true;
                    self.shared.playing.store(true, Relaxed);
                    self.shared.stopped_at_end.store(false, Relaxed);
                    // automated targets start at their value here, without gliding from
                    // whatever the last pass (or the static value) left them at — the
                    // envelope is authoritative from the first block (a landed knob holds
                    // its parameter only while STOPPED, and is audible there through
                    // auditions and the typing piano)
                    self.settle_automation();
                    self.jump();
                }
                Cmd::EndTake { stop, fallback_skip, pdc } => self.end_take(stop, fallback_skip, pdc),
                Cmd::LoopTo(from) => self.beat = from,
                Cmd::PunchIn { rec_loop } => {
                    if self.playing {
                        self.rec = true;
                        self.rec_loop = rec_loop;
                        self.rec_start = self.beat;
                        self.rec_drain = 0;
                        self.shared.set_rec_start(self.beat);
                    }
                }
                Cmd::Stop => {
                    self.stop_preset_preview();
                    self.stop(false);
                }
                Cmd::Silence => self.silence(),
                Cmd::Flags { metro, monitor } => {
                    self.metro = metro;
                    self.monitor = monitor;
                }
                Cmd::Watch { ids, n } => {
                    self.watch = ids;
                    self.watch_n = n as usize;
                }
                Cmd::Preview(p) => self.replace_preview(p),
                Cmd::Audition { chan, key, vel, len, pattern } => {
                    let tl = &*self.timeline;
                    if let Some(i) = tl.chans.iter().position(|c| c.id == chan) {
                        let ch = &tl.chans[i];
                        let home = pattern.and_then(|id| tl.pats.iter().find(|p| p.id == id)).and_then(|p| p.home);
                        // over a pattern loop it sounds like the loop: no playlist track's insert
                        let ins = if self.pat_play.is_some() { ch.insert.unwrap_or(0) } else { ch.insert.or(home).unwrap_or(ch.home) };
                        play(
                            &mut self.voices,
                            &mut self.synths,
                            &mut self.plugs,
                            ch,
                            i,
                            Dest::Insert(ins),
                            0,
                            NoteEnd::Release(len),
                            key,
                            vel,
                            1.0,
                            0.0,
                            self.sr,
                        );
                    }
                }
                Cmd::MidiNote { chan, key, vel, on, ins } => {
                    let tl = &*self.timeline;
                    if on {
                        if let Some(i) = tl.chans.iter().position(|c| c.id == chan) {
                            let ch = &tl.chans[i];
                            // never through an unrelated armed track: a vocal chain (compressor, pitch
                            // correction) mangles chords that sound right in the piano roll
                            let ins = if self.pat_play.is_some() {
                                ch.insert.unwrap_or(0)
                            } else {
                                ch.insert.or(ch.heard).or(ins).unwrap_or(ch.home)
                            };
                            if ch.kind == VoiceKind::Synth {
                                if let Some(s) = self.synths.get(chan) {
                                    s.key_down(key, vel, Dest::Insert(ins));
                                }
                            } else if ch.kind == VoiceKind::Plugin {
                                if let Some(s) = self.plugs.get(chan) {
                                    s.key_down(key, vel, Dest::Insert(ins));
                                }
                            } else {
                                self.voices.note_on(ch, i, Dest::Insert(ins), key, vel);
                            }
                        }
                    } else {
                        self.voices.note_off(&tl.chans, chan, key);
                        self.synths.key_up(chan, key);
                        self.plugs.key_up(chan, key);
                    }
                }
                Cmd::MidiSustain(down) => {
                    self.voices.sustain(&self.timeline.chans, down);
                    self.synths.sustain(down);
                    self.plugs.sustain(down);
                }
                Cmd::MidiBend(st) => {
                    self.voices.set_bend(st);
                    self.synths.set_bend(st);
                    self.plugs.set_bend(st);
                }
                Cmd::MidiOff => {
                    self.voices.all_notes_off();
                    self.synths.all_notes_off();
                    self.plugs.all_notes_off();
                }
                Cmd::MidiMod(v) => {
                    self.synths.set_wheel(v);
                    self.plugs.set_wheel(v);
                }
                Cmd::MidiCc { cc, val } => self.cc_event(cc, val),
                Cmd::CcArm { cc, anchor } => self.cc_arms[cc as usize] = Some(anchor),
                Cmd::CcManual { cc, value } => {
                    let st = &mut self.cc_state[cc as usize];
                    st.glide = value;
                    // Keep the controller's last physical position so its next movement
                    // can pick up immediately if it actually crosses the manual value.
                    st.target = value;
                    st.picked = false;
                    st.active = false;
                    st.inert = false;
                    self.cc_arms[cc as usize] = None;
                }
                Cmd::CcReset => {
                    // nothing of the replaced project's pickups survives it — not a glide
                    // still writing its value, not a pending anchor: every binding of the
                    // new project waits for its own anchor (inert, even one it holds
                    // unchanged) until the load path arms it
                    for st in self.cc_state.iter_mut() {
                        rearm(st);
                    }
                    self.cc_arms.fill(None);
                }
                Cmd::PlugAdd(s) => {
                    if let Some(old) = self.plugs.add(s) {
                        self.trash(Garbage::Plug(old));
                    }
                }
                Cmd::PlugRemove(id) => {
                    if let Some(old) = self.plugs.remove(id) {
                        self.trash(Garbage::Plug(old));
                    }
                }
                Cmd::SynthAdd(s) => {
                    if let Some(old) = self.synths.add(s) {
                        self.trash(Garbage::Synth(old));
                    }
                }
                Cmd::SynthPatch { chan, patch } => {
                    if let Some(s) = self.synths.get(chan) {
                        s.set_patch(&patch);
                    }
                    self.trash(Garbage::Patch(patch));
                }
                Cmd::SynthRemove(id) => {
                    if let Some(old) = self.synths.remove(id) {
                        self.trash(Garbage::Synth(old));
                    }
                }
                Cmd::PatPlay { id, from, range, gen } => {
                    if id.is_some() && self.playing {
                        self.stop(false);
                    }
                    if id.is_some() && self.pat_play == id {
                        // a jump inside a playing loop: what sounds now must not ring on
                        self.voices.clear();
                        self.synths.stop_all();
                        self.plugs.stop_all();
                    }
                    self.set_pat_play(id);
                    self.pat_range = range;
                    if id.is_some() {
                        self.stop_preset_preview();
                        self.pat_beat = if from.is_finite() { from.max(0.0) } else { 0.0 };
                        self.shared.pat_beat.store(self.pat_beat.to_bits(), Relaxed);
                        self.jump();
                    }
                    // last, and Release: a reader that sees this generation also sees the
                    // new loop's position, never the previous loop's beat under the new name
                    self.shared.pat_gen.store(gen, Release);
                }
                Cmd::PatRange(range, gen) => {
                    self.pat_range = range;
                    // a position outside the new range moves to its start now (as the next
                    // block would), so the beat published with the generation is in range
                    let len = self.pat_play.and_then(|pid| self.timeline.pats.iter().find(|p| p.id == pid)).map(|p| p.len);
                    if let Some(len) = len.filter(|l| *l > 0.0) {
                        let (la, lb) = loop_span(range, len);
                        if !(la..lb).contains(&self.pat_beat) {
                            self.pat_beat = la;
                            self.shared.pat_beat.store(self.pat_beat.to_bits(), Relaxed);
                        }
                    }
                    self.shared.pat_gen.store(gen, Release);
                }
            }
        }
    }

    fn set_pat_play(&mut self, id: Option<Id>) {
        self.pat_play = id;
        self.pat_beat = 0.0;
        self.pat_range = None;
        self.shared.pat_beat.store((if id.is_some() { 0f64 } else { -1f64 }).to_bits(), Relaxed);
    }

    /// The pattern loop preview: schedules the notes of `[pat_beat, +n samples)` and wraps at
    /// the end of the loop range (the whole pattern without one). Notes starting before the
    /// range are not played; one starting inside it plays its full length.
    fn schedule_pattern(&mut self, n: usize, bps: f64, spb: f64) {
        let Some(pid) = self.pat_play else { return };
        let tl = &*self.timeline;
        let Some(pat) = tl.pats.iter().find(|p| p.id == pid) else {
            self.set_pat_play(None);
            return;
        };
        if pat.len <= 0.0 {
            return;
        }
        let (la, lb) = loop_span(self.pat_range, pat.len);
        let span = lb - la;
        if !(la..lb).contains(&self.pat_beat) {
            self.pat_beat = la;
        }
        // positions in the loop, from its start
        let b0 = self.pat_beat - la;
        let b1 = b0 + n as f64 * bps;
        let (r0, r1) = ((b0 / span).floor() as i64, (b1 / span).floor() as i64);
        // slide notes after the notes they bend (a slide moves what has started by then)
        for slides in [false, true] {
            for r in r0..=r1 {
                for nt in pat.notes.iter().filter(|nt| nt.slide == slides) {
                    if nt.beat < la || nt.beat >= lb {
                        continue;
                    }
                    let nb = r as f64 * span + nt.beat - la;
                    if nb < b0 || nb >= b1 {
                        continue;
                    }
                    let Some(ch) = tl.chans.get(nt.chan) else { continue };
                    if !ch.on {
                        continue;
                    }
                    // PAT mode plays the pattern itself, not its place in the song: a channel without
                    // an insert of its own goes to the master, not through the insert (and effects) of
                    // the playlist track its clip is on
                    let ins = ch.insert.unwrap_or(0);
                    let delay = ((nb - b0) / bps) as u32;
                    if slides {
                        slide(&mut self.voices, &mut self.synths, ch, delay, nt.key, (nt.len * spb) as f32 * self.sr);
                        continue;
                    }
                    play(
                        &mut self.voices,
                        &mut self.synths,
                        &mut self.plugs,
                        ch,
                        nt.chan,
                        Dest::Insert(ins),
                        delay,
                        nt.end((nt.len * spb) as f32),
                        nt.key,
                        nt.vel,
                        1.0,
                        nt.pan,
                        self.sr,
                    );
                }
            }
        }
        // the metronome counts the pattern's beats (accent on each of its bars — `pat.bar`,
        // which may land off the beat: 7/8's second bar starts at local beat 3.5), as in the song
        if self.metro {
            // `pat.bar` is sanitized when the timeline is built (`Pattern::bar_beats`: at
            // least 1/16 and whole steps). Both walks cover only this block's window of each
            // pass, so a block's work is bounded by its length, not the pattern's.
            let bar = pat.bar;
            for r in r0..=r1 {
                let off = r as f64 * span - la; // pattern beat `p` plays at `off + p`
                let (lo, hi) = ((b0 - off).max(la), (b1 - off).min(lb));
                let mut p = lo.ceil();
                while p < hi {
                    let k = (p / bar).round();
                    let accent = (k * bar - p).abs() < 1e-6;
                    self.voices.click(accent, ((off + p - b0) / bps).max(0.0) as u32);
                    p += 1.0;
                }
                // the fractional bar starts the beat walk misses (7/8's 3.5)
                let mut k = (lo / bar - 1e-9).ceil();
                while k * bar < hi {
                    let s = k * bar;
                    if (s - s.round()).abs() > 1e-6 {
                        self.voices.click(true, ((off + s - b0) / bps).max(0.0) as u32);
                    }
                    k += 1.0;
                }
            }
        }
        self.pat_beat = la + b1.rem_euclid(span);
        self.shared.pat_beat.store(self.pat_beat.to_bits(), Relaxed);
    }

    fn stop(&mut self, at_end: bool) {
        self.playing = false;
        self.rec = false;
        self.rec_loop = false;
        self.shared.playing.store(false, Relaxed);
        self.shared.recording.store(false, Relaxed);
        if at_end {
            self.shared.stopped_at_end.store(true, Relaxed);
        }
        // tails of instruments keep ringing; effect tails too (a second Stop: `silence`)
    }

    fn stop_preset_preview(&mut self) {
        if self.preview.as_ref().is_some_and(|p| p.preset) {
            self.replace_preview(None);
        }
    }

    fn replace_preview(&mut self, next: Option<Box<Preview>>) {
        let next_is_preset = next.as_ref().is_some_and(|p| p.preset);
        if let Some(mut old) = std::mem::replace(&mut self.preview, next) {
            if (old.preset || next_is_preset) && old.pos > old.start {
                old.shorten_to_fade();
                if let Some(tail) = self.preview_tail.replace(old) {
                    self.trash(Garbage::Preview(tail));
                }
            } else {
                self.trash(Garbage::Preview(old));
            }
        }
        if next_is_preset || self.preview.is_none() {
            fset(&self.shared.preview_pos, -1.0);
        }
    }

    /// See [`Cmd::Silence`]. Allocation-free: buffers are zeroed in place, the preview goes to
    /// the garbage queue. Hosted plugins get note-offs (their own effect tails are theirs).
    fn silence(&mut self) {
        self.voices.clear();
        self.synths.silence();
        self.plugs.stop_all();
        self.stop_preset_preview();
        if let Some(old) = self.preview.take() {
            fset(&self.shared.preview_pos, -1.0);
            self.trash(Garbage::Preview(old));
        }
        for ins in self.graph.inserts.iter_mut() {
            for slot in ins.fx.iter_mut() {
                if let Some(p) = slot.proc.as_mut() {
                    p.reset();
                }
                slot.dly_l.fill(0.0);
                slot.dly_r.fill(0.0);
            }
            ins.pdc_l.fill(0.0);
            ins.pdc_r.fill(0.0);
        }
        // what was heard last ramps to zero instead of stopping dead
        if self.last.0.abs() > 1e-6 || self.last.1.abs() > 1e-6 {
            self.dc = self.last;
            self.dc_pos = 0;
        }
    }

    fn end_take(&mut self, stop: bool, fallback_skip: usize, pdc: usize) {
        if self.shared.recording.swap(false, Relaxed) {
            self.rec_drain = self.shared.take_latency().map_or(fallback_skip, |io| io as usize + pdc);
        }
        // While playing after punch-out, keep the run's extent until the take has landed.
        self.rec_start = f64::INFINITY;
        if stop {
            self.stop(false);
        }
        if self.rec_drain == 0 {
            self.shared.finishing_take.store(false, Release);
        }
    }

    fn capture_input(&mut self, input: Option<(&[f32], &[f32])>, start: usize, end: usize) {
        if let Some((left, right)) = input {
            for (&l, &r) in left.iter().zip(right).take(end).skip(start) {
                if self.record.slots() < 2 {
                    break;
                }
                // NaN is the pass marker: never let it in from the device.
                let _ = self.record.push(if l.is_finite() { l } else { 0.0 });
                let _ = self.record.push(if r.is_finite() { r } else { 0.0 });
            }
        }
    }

    /// Renders `out_l.len()` frames. `input` is the device input for the same period, if any.
    pub fn process(&mut self, out_l: &mut [f32], out_r: &mut [f32], input: Option<(&[f32], &[f32])>) {
        let t0 = Instant::now();
        // device callback and offline render alike: decaying filters must not crawl through denormals
        let _no_denormals = crate::processor::NoDenormals::new();
        self.drain();
        let n = out_l.len();
        let period = n as f32 / self.sr;
        let pre = self.pre_roll(t0, n, period as f64);
        let mut pos = 0;
        while pos < n {
            let m = (n - pos).min(self.max_block);
            let inp = input.map(|(l, r)| (&l[pos.min(l.len())..(pos + m).min(l.len())], &r[pos.min(r.len())..(pos + m).min(r.len())]));
            let mute = self.preroll.min(m);
            self.block(pos, m, out_l, out_r, inp, mute, false);
            self.preroll -= mute;
            pos += m;
        }
        // nothing is dispatched until the next callback: the workers park instead of spinning
        if let Some(p) = self.pool.as_ref() {
            p.rest();
        }
        let spent = t0.elapsed().as_secs_f32();
        // later than the audio it rendered lasts: the device ran dry before this block arrived
        // (the pre-roll counts here: the deadline is missed all the same)
        if missed_deadline(spent, period) {
            self.shared.add_underrun();
        }
        // the pre-roll is not this callback's load (the meter would only show its spike)
        let load = (spent - pre).max(0.0) / period.max(1e-6);
        let prev = fget(&self.shared.cpu);
        fset(&self.shared.cpu, if load > prev { load } else { prev * 0.95 + load * 0.05 });
    }

    /// Renders pre-roll frames before this callback's own `n` while the deadline allows:
    /// another block only if it and the callback's own frames still fit the budget at the
    /// slowest per-frame cost seen in this pre-roll (bounded: at most one block over the
    /// estimate). Allocation-free; the blocks go to scratch and are not heard. Returns the
    /// seconds spent.
    fn pre_roll(&mut self, t0: Instant, n: usize, period: f64) -> f32 {
        let Some(budget) = self.instant else {
            return 0.0;
        };
        if self.preroll == 0 {
            return 0.0;
        }
        let tp = Instant::now();
        let limit = period * budget as f64;
        // the first block is small: it measures what a frame costs
        let full = n.min(self.max_block);
        let mut m = if self.pre_cost > 0.0 || !limit.is_finite() { full } else { 64.min(full) };
        while self.preroll > 0 {
            let m_now = m.min(self.preroll);
            if limit.is_finite() && t0.elapsed().as_secs_f64() + self.pre_cost * (m_now + n) as f64 > limit {
                break;
            }
            let tb = Instant::now();
            let (mut l, mut r) = (std::mem::take(&mut self.pre_l), std::mem::take(&mut self.pre_r));
            self.block(0, m_now, &mut l, &mut r, None, m_now, true);
            (self.pre_l, self.pre_r) = (l, r);
            self.pre_cost = self.pre_cost.max(tb.elapsed().as_secs_f64() / m_now as f64);
            self.preroll -= m_now;
            m = full;
        }
        if self.preroll == 0 {
            self.pre_cost = 0.0; // the next pre-roll measures afresh
        }
        tp.elapsed().as_secs_f32()
    }

    /// One block of `n` frames into `out_*[at..]`. The first `mute` frames of the music are
    /// not heard (pre-roll); `ahead`: a pre-roll block rendered ahead of the device clock
    /// (no device input, no preview: those follow the real clock).
    #[allow(clippy::too_many_arguments)]
    fn block(
        &mut self,
        at: usize,
        n: usize,
        out_l: &mut [f32],
        out_r: &mut [f32],
        input: Option<(&[f32], &[f32])>,
        mute: usize,
        ahead: bool,
    ) {
        let sr = self.sr;
        // only buffers written during the last block have to be cleared; while nothing wrote
        // into a buffer it is known zeros, and its writers are the only ones who can say when
        // that stopped being true (write-side, see the `dirty` flags). Clear exactly what the
        // last block could have written: the current block's length would miss stale samples
        // when a short block follows a long one.
        let g = &mut *self.graph;
        for (ti, (l, r)) in g.track_bufs.iter_mut().enumerate() {
            if g.track_dirty[ti] {
                l[..g.cleared_n].fill(0.0);
                r[..g.cleared_n].fill(0.0);
                g.track_dirty[ti] = false;
            }
        }
        for ins in g.inserts.iter_mut() {
            if ins.dirty {
                ins.l[..g.cleared_n].fill(0.0);
                ins.r[..g.cleared_n].fill(0.0);
                ins.dirty = false;
            }
        }
        g.cleared_n = n;
        self.click[..n].fill(0.0);

        let block_beat = self.beat;
        // the block-start tempo: what ProcessCtx reports (the preview overrides it with its
        // own playhead's tempo below; time itself flows through the map, not this value)
        let bpm = self.timeline.tempo.bpm_at(block_beat);

        if self.rec_drain > 0 && !ahead {
            if self.shared.finishing_take.load(Acquire) {
                let frames = self.rec_drain.min(n);
                self.capture_input(input, 0, frames);
                self.rec_drain -= frames;
            } else {
                self.rec_drain = 0;
            }
            if self.rec_drain == 0 {
                self.shared.finishing_take.store(false, Release);
            }
        }

        // ---- schedule & render the timeline
        if self.playing {
            let mut p = 0usize;
            while p < n && self.playing {
                let (ls, le) = if self.rec {
                    match self.timeline.loop_range {
                        Some(lr) if self.rec_loop && lr.1 > lr.0 => lr,
                        _ => (0.0, crate::model::TOTAL_BEATS),
                    }
                } else {
                    self.timeline.loop_range.unwrap_or((0.0, self.timeline.song_end))
                };
                // one schedule call sees one tempo: split the block at the next tempo point.
                // Frames to every boundary are integrated through the map — with a ramp, the
                // segment-start spb is only the block-average at its very start, and freezing
                // it for the transport drifts off the real time (a beat 0.99 note would not
                // play); a constant map makes the integral exactly the old beat × spb math.
                // Each pass advances at least one sample, so dense points just make passes.
                let tempo = &self.timeline.tempo;
                let spb = 60.0 / tempo.bpm_at(self.beat);
                let bps = 1.0 / (spb * sr as f64);
                let left = (tempo.seconds_between(self.beat, le) * sr as f64).ceil();
                let mut seg = (left.max(1.0) as usize).min(n - p);
                if let Some(tb) = tempo.next_break_after(self.beat) {
                    let to_point = (tempo.seconds_between(self.beat, tb) * sr as f64).ceil().max(1.0) as usize;
                    seg = seg.min(to_point);
                }
                let b0 = self.beat;
                let b1 = tempo.beat_at(tempo.seconds_at(b0) + seg as f64 / sr as f64);

                // `seg` is rounded up to whole samples, so `b1` can pass the loop end by up to a
                // sample; events in `[le, b1)` belong to the beat after the wrap (or after the
                // song end), not to this pass: a kick on the next bar's downbeat would sound
                // here as well as at the loop start
                self.schedule(b0, b1.min(le), p, seg, bps, spb);
                // record input
                if self.rec && b1 > self.rec_start && input.is_some() {
                    let first = if b0 >= self.rec_start { 0 } else { (((self.rec_start - b0) / bps).ceil() as usize).min(seg) };
                    if first < seg {
                        // The punch-in beat only gates the first pass (and the count-in).
                        self.rec_start = f64::NEG_INFINITY;
                        self.shared.recording.store(true, Relaxed);
                        self.capture_input(input, p + first, p + seg);
                    }
                }
                self.beat = b1;
                p += seg;
                if self.beat >= le - 1e-9 {
                    if self.rec && !self.rec_loop {
                        self.stop(true);
                    } else {
                        self.beat = ls;
                        self.wrapped = Some((ls, le));
                        // loop recording: a NaN frame tells the engine a new pass (take) begins
                        if self.shared.recording.load(Relaxed) && self.record.slots() >= 2 {
                            let _ = self.record.push(f32::NAN);
                            let _ = self.record.push(f32::NAN);
                        }
                    }
                }
            }
        }
        if self.playing {
            // the clips of this block are mixed: the next one glides from what they played
            // (stopped, nothing renders from the clips, so there is nothing to glide from).
            // Before the CC pass below: the snapshot must hold what the LAST block ended
            // with (an envelope's write), never a value a CC glide writes after this point
            for c in self.timeline.clips.iter_mut() {
                c.gain0 = c.gain;
                c.pan0 = c.pan;
            }
        }
        // MIDI keeps gliding while an envelope owns the target, but only the envelope writes
        // to it. The controller's held value is available when playback stops.
        apply_cc(&mut self.timeline, &mut self.graph, &mut self.synths, &mut self.cc_state, n, self.sr, self.playing.then_some(block_beat));
        if self.playing {
            apply_automation(&mut self.timeline, &mut self.graph, &mut self.synths, block_beat);
        }
        let shared_beat = if self.playing { self.beat } else { block_beat };
        self.shared.beat.store(shared_beat.to_bits(), Relaxed);
        let heard = if self.playing { self.heard(shared_beat) } else { shared_beat };
        self.shared.heard.store(heard.to_bits(), Relaxed);
        // tempo-locked effects follow the pattern loop preview like the song
        let pat_ctx = if !self.playing && self.pat_play.is_some() { Some(self.pat_beat) } else { None };
        // PAT mode plays at one constant tempo — the project's base BPM (FL's behavior): the
        // preview's playhead wraps inside the pattern, so the song's map would re-read its
        // points on every loop pass — and the context the processors see follows the same
        // playhead as `beat` does
        let pat_bpm = self.timeline.bpm;
        let pat_spb = 60.0 / pat_bpm;
        let ctx_bpm = if pat_ctx.is_some() { pat_bpm } else { bpm };
        self.schedule_pattern(n, 1.0 / (pat_spb * sr as f64), pat_spb);
        self.voices.render(
            n,
            &mut self.graph.track_bufs,
            &mut self.graph.inserts,
            &mut self.click[..n],
            &self.timeline.chans,
            &mut self.graph.track_dirty,
        );
        self.synths.render(
            n,
            &mut self.graph.track_bufs,
            &mut self.graph.inserts,
            &self.timeline.chans,
            ctx_bpm,
            self.pool.as_ref(),
            &mut self.graph.track_dirty,
        );
        if !self.plugs.is_empty() {
            let ctx = match pat_ctx {
                Some(b) => ProcessCtx { sample_rate: sr, bpm: ctx_bpm, beat: b, playing: true },
                None => ProcessCtx { sample_rate: sr, bpm: ctx_bpm, beat: block_beat, playing: self.playing },
            };
            let _no_denormals = crate::processor::NoDenormals::new();
            self.plugs.render(
                n,
                &mut self.graph.track_bufs,
                &mut self.graph.inserts,
                &self.timeline.chans,
                &ctx,
                &mut self.graph.track_dirty,
            );
        }
        // what this block played is where the next one glides from
        for c in self.timeline.chans.iter_mut() {
            c.gain0 = c.gain;
            c.pan0 = c.pan;
        }

        // ---- input level + monitoring
        // low-latency monitoring: the armed track's own insert (not the master) takes the
        // live input past its PDC delay and its look-ahead effects (see `InsertRt::low_lat`)
        let mon_ins = match input {
            // a pre-roll block has no device input: the monitoring set-up stays as it is
            _ if ahead => self.graph.mon_ins,
            Some(_) if self.monitor => self
                .graph
                .monitor_track
                .and_then(|t| self.graph.tracks.get(t))
                .map(|t| t.insert)
                .filter(|&k| k > 0 && k < self.graph.inserts.len()),
            _ => None,
        };
        if mon_ins != self.graph.mon_ins {
            // the delay lines change place: start them empty (a short gap, never stale audio)
            let g = &mut *self.graph;
            for k in [g.mon_ins, mon_ins].into_iter().flatten() {
                if let Some(ins) = g.inserts.get_mut(k) {
                    ins.pdc_l.fill(0.0);
                    ins.pdc_r.fill(0.0);
                    ins.low_lat = mon_ins == Some(k);
                }
            }
            g.mon.0.clear();
            g.mon.1.clear();
            g.mon_ins = mon_ins;
        }
        if let Some((il, ir)) = input {
            let pk = il.iter().chain(ir.iter()).fold(0f32, |a, b| a.max(b.abs()));
            fmax(&self.shared.in_level, pk);
            if self.monitor && mon_ins.is_none() {
                if let Some(t) = self.graph.monitor_track {
                    if let Some((l, r)) = self.graph.track_bufs.get_mut(t) {
                        self.graph.track_dirty[t] = true;
                        for i in 0..n.min(il.len()) {
                            l[i] += il[i];
                            r[i] += ir[i];
                        }
                    }
                }
            }
        }

        // ---- tracks → inserts
        let g = &mut *self.graph;
        for (ti, t) in g.tracks.iter().enumerate() {
            let Some(ins) = g.inserts.get_mut(t.insert) else { continue };
            if !t.on || !g.track_dirty[ti] {
                // a track that wrote nothing this block would only add its zeros
                continue;
            }
            let (tl, tr) = &g.track_bufs[ti];
            ins.dirty = true;
            for i in 0..n {
                ins.l[i] += tl[i] * t.gain;
                ins.r[i] += tr[i] * t.gain;
            }
        }
        // monitoring with no track to monitor through (nothing armed or being recorded): dry on the master
        if self.monitor && g.monitor_track.is_none() {
            if let (Some((il, ir)), Some(m)) = (input, g.inserts.first_mut()) {
                m.dirty = true;
                for i in 0..n.min(il.len()) {
                    m.l[i] += il[i];
                    m.r[i] += ir[i];
                }
            }
        }

        if let Some(k) = mon_ins {
            // playback on the monitored insert is compensated before the chain; the live
            // input joins after the delay, scaled and muted by its track like the playback
            let ins = &mut g.inserts[k];
            ins.dirty = true;
            g.mon.0.run(&mut ins.l[..n]);
            g.mon.1.run(&mut ins.r[..n]);
            if let (Some(t), Some((il, ir))) = (g.monitor_track.and_then(|t| g.tracks.get(t)).filter(|t| t.on), input) {
                for i in 0..n.min(il.len()) {
                    ins.l[i] += il[i] * t.gain;
                    ins.r[i] += ir[i] * t.gain;
                }
            }
        }

        // ---- inserts (non-master first), then master
        let ctx = match pat_ctx {
            Some(b) => ProcessCtx { sample_rate: sr, bpm: ctx_bpm, beat: b, playing: true },
            None => ProcessCtx { sample_rate: sr, bpm: ctx_bpm, beat: block_beat, playing: self.playing },
        };
        let count = g.inserts.len();
        if count > 0 {
            let (enabled, watch) = (self.skip_silent, &self.watch[..self.watch_n]);
            let aligned = ctx.playing || self.instant.is_none();
            // the mix assistant hears what plays (song or pattern loop), not live auditions
            let listen = ctx.playing && !self.mask_taps.is_empty() && self.shared.assist.load(Relaxed);
            for ins in g.inserts.iter_mut() {
                ins.want_post = !ins.sends.is_empty() || ins.is_key || listen;
            }
            // level by level (`crate::routing`): an insert runs once everything sending into it
            // (and every insert it takes a sidechain from) has; the inserts of one level are
            // independent of each other
            for lv in 0..=g.depth {
                for ins in g.inserts.iter_mut().skip(1).filter(|i| i.level == lv) {
                    ins.take_sends(n);
                }
                let keys = &g.keys;
                // waking the workers costs more than it saves unless at least two chains of this
                // level have work: a parked chain with nothing written into it is skipped at once
                let busy = || g.inserts[1..].iter().filter(|i| i.level == lv && (i.dirty || !i.parked)).nth(1).is_some();
                if let Some(pool) = self.pool.as_ref().filter(|_| count > 2 && busy()) {
                    // the pool's threads take this level's chains one by one. A chain with a
                    // watched effect writes the analysis taps: this thread runs it.
                    let shared = &*self.shared;
                    let watched = |ins: &InsertRt| !watch.is_empty() && ins.fx.iter().any(|s| watch.contains(&s.id));
                    pool.for_each_mut(&mut g.inserts[1..], &|j, ins| {
                        if ins.level == lv && !watched(ins) {
                            let mut no_taps = Taps { input: Vec::new(), output: Vec::new() };
                            process_insert(ins, j + 1, n, &ctx, aligned, enabled, &[], &mut no_taps, shared, keys);
                        }
                    });
                    if !watch.is_empty() {
                        for (k, insert) in g.inserts.iter_mut().enumerate().skip(1) {
                            if insert.level == lv && watched(insert) {
                                process_insert(insert, k, n, &ctx, aligned, enabled, watch, &mut self.taps, shared, keys);
                            }
                        }
                    }
                } else {
                    for (k, insert) in g.inserts.iter_mut().enumerate().skip(1) {
                        if insert.level == lv {
                            process_insert(insert, k, n, &ctx, aligned, enabled, watch, &mut self.taps, &self.shared, keys);
                        }
                    }
                }
                // sidechains of this level, for the deeper levels that listen to them
                for (k, ins) in g.inserts.iter().enumerate().skip(1) {
                    if ins.level == lv && ins.is_key {
                        let key = &mut g.keys[k][..n];
                        if ins.idle {
                            key.fill(0.0);
                        } else {
                            for (i, x) in key.iter_mut().enumerate() {
                                *x = 0.5 * (ins.post_l[i] + ins.post_r[i]);
                            }
                        }
                    }
                }
                if lv < g.depth {
                    send_level(&mut g.inserts, lv, n, &mut self.tmp_l, &mut self.tmp_r);
                }
            }
            let (head, tail) = g.inserts.split_at_mut(1);
            let master = &mut head[0];
            for ins in tail.iter().filter(|i| !i.idle && i.to_master) {
                master.dirty = true;
                for i in 0..n {
                    master.l[i] += ins.l[i];
                    master.r[i] += ins.r[i];
                }
            }
            process_insert(master, 0, n, &ctx, aligned, enabled, watch, &mut self.taps, &self.shared, &g.keys);
            if listen {
                for (ins, tap) in g.inserts.iter().zip(self.mask_taps.iter_mut()).skip(1) {
                    // a full ring drops the block (the detector only loses a little time)
                    if let Ok(mut chunk) = tap.write_chunk(n) {
                        let (a, b) = chunk.as_mut_slices();
                        for (i, x) in a.iter_mut().chain(b.iter_mut()).enumerate() {
                            *x = if ins.idle { 0.0 } else { 0.5 * (ins.post_l[i] + ins.post_r[i]) };
                        }
                        chunk.commit_all();
                    }
                }
            }
        }

        // ---- out: master + click (delayed like the music) + preview
        g.click.run(&mut self.click[..n]);
        let (ml, mr) = match g.inserts.first() {
            Some(m) => (&m.l[..n], &m.r[..n]),
            None => (&self.tmp_l[..n], &self.tmp_r[..n]),
        };
        if ahead {
            return;
        }
        let ramp = ((DECLICK_S * sr) as usize).max(1);
        for i in 0..n {
            let (mut a, mut b) = if i < mute { (0.0, 0.0) } else { (ml[i] + self.click[i] * 0.6, mr[i] + self.click[i] * 0.6) };
            if i >= mute && self.fade_pos < ramp {
                let w = self.fade_pos as f32 / ramp as f32;
                a *= w;
                b *= w;
                self.fade_pos += 1;
            }
            if self.dc_pos < ramp {
                let w = 1.0 - self.dc_pos as f32 / ramp as f32;
                a += self.dc.0 * w;
                b += self.dc.1 * w;
                self.dc_pos += 1;
            }
            out_l[at + i] = a;
            out_r[at + i] = b;
        }
        if n > 0 {
            self.last = (out_l[at + n - 1], out_r[at + n - 1]);
        }
        if let Some(tail) = self.preview_tail.as_mut() {
            tail.mix(&mut out_l[at..at + n], &mut out_r[at..at + n], sr);
            if tail.pos >= tail.end {
                let done = self.preview_tail.take().unwrap();
                self.trash(Garbage::Preview(done));
            }
        }
        if let Some(pv) = self.preview.as_mut() {
            pv.mix(&mut out_l[at..at + n], &mut out_r[at..at + n], sr);
            if !pv.preset {
                fset(&self.shared.preview_pos, (pv.pos / pv.audio.sr as f64) as f32);
            }
            if pv.pos >= pv.end {
                let done = self.preview.take().unwrap();
                fset(&self.shared.preview_pos, -1.0);
                self.trash(Garbage::Preview(done));
            }
        }
    }

    /// The beat leaving the mixer while `beat` is rendered: the playback latency earlier
    /// (a time, so it is subtracted in seconds and converted back through the map),
    /// wrapped back into the loop after a wrap, never before the run's start.
    fn heard(&self, beat: f64) -> f64 {
        let tempo = &self.timeline.tempo;
        // the latency is a time: subtract it in seconds and come back through the map. Before
        // beat 0 the map back-extrapolates linearly at the opening tempo, and the wrap arms
        // below fold that (negative) position back into the loop.
        let sec = tempo.seconds_at(beat) - self.graph.click.buf.len() as f64 / f64::from(self.sr);
        let h = if sec < 0.0 { sec / (60.0 / tempo.bpm_at(0.0)) } else { tempo.beat_at(sec) };

        match self.wrapped {
            Some((ls, le)) if h < ls => (h + (le - ls)).max(ls),
            Some(_) => h,
            None => h.max(self.run_start),
        }
    }

    fn schedule(&mut self, b0: f64, b1: f64, at: usize, n: usize, bps: f64, spb: f64) {
        // beat → frames goes through the map: with ramps the segment-start spb is only the
        // block's average at its start, and an event's real delay is the integrated time
        let tempo = &self.timeline.tempo;
        let sr = self.sr;
        let delay_of = |beat: f64| (tempo.seconds_between(b0, beat) * f64::from(sr)) as u32 + at as u32;
        // metronome & count-in clicks: one per beat (the quarter grid), the accent on each
        // bar start of the signature map. A change can put bar starts between beats — 7/8's
        // second bar opens at beat 3.5 — so the fractional starts get their own pass below.
        let sig = &self.timeline.sig;
        let mut b = b0.ceil();
        while b < b1 {
            if self.metro || b < self.count_end {
                let accent = sig.is_bar_start(b);
                self.voices.click(accent, delay_of(b));
            }
            b += 1.0;
        }
        if self.metro || b0 < self.count_end {
            // from the first bar start at or after `b0` (a block that begins exactly on 7/8's
            // 3.5 accents it); bar starts strictly increase, so the walk ends within the block
            let (mut bar, mut start) = sig.next_bar_start(b0);
            while start < b1 {
                if (start - start.round()).abs() > 1e-6 && (self.metro || start < self.count_end) {
                    self.voices.click(true, delay_of(start));
                }
                bar += 1.0;
                start = sig.beat_at_bar(bar);
            }
        }
        let tl = &*self.timeline;
        for c in tl.clips.iter() {
            if c.end <= b0 || c.start >= b1 {
                continue;
            }
            match &c.src {
                ClipSrc::Pat(pi) => {
                    let Some(pat) = tl.pats.get(*pi) else { continue };
                    if pat.len <= 0.0 {
                        continue;
                    }
                    let base = c.start - c.offset;
                    let lo = b0.max(c.start);
                    let hi = b1.min(c.end);
                    let r0 = ((lo - base) / pat.len).floor() as i64 - 1;
                    let r1 = ((hi - base) / pat.len).floor() as i64;
                    // slide notes after the notes they bend (a slide moves what has started by then)
                    for slides in [false, true] {
                        for r in r0..=r1 {
                            for nt in pat.notes.iter().filter(|nt| nt.slide == slides) {
                                let nb = base + r as f64 * pat.len + nt.beat;
                                if nb >= lo && nb < hi {
                                    let Some(ch) = tl.chans.get(nt.chan) else { continue };
                                    if !ch.on {
                                        continue;
                                    }
                                    let delay = delay_of(nb);
                                    if slides {
                                        // the glide's length is the real time across its clipped
                                        // beat interval, not its beats at the onset's tempo
                                        let len = (tempo.seconds_between(nb, nb + nt.len.min(c.end - nb)) * f64::from(sr)) as f32;
                                        slide(&mut self.voices, &mut self.synths, ch, delay, nt.key, len);
                                        continue;
                                    }
                                    let end = nt.end(tempo.seconds_between(nb, nb + nt.len.min(c.end - nb)) as f32);
                                    let (dest, gain) = match ch.insert {
                                        None => (Dest::Track(c.track), 1.0),
                                        // routed past the track: the track still mutes and scales it
                                        Some(k) => match self.graph.tracks.get(c.track) {
                                            Some(t) if t.on => (Dest::Insert(k), t.gain),
                                            _ => continue,
                                        },
                                    };
                                    play(
                                        &mut self.voices,
                                        &mut self.synths,
                                        &mut self.plugs,
                                        ch,
                                        nt.chan,
                                        dest,
                                        delay,
                                        end,
                                        nt.key,
                                        nt.vel,
                                        gain,
                                        nt.pan,
                                        self.sr,
                                    );
                                }
                            }
                        }
                    }
                }
                ClipSrc::Auto(_) => {}
                ClipSrc::Comp(cp) => {
                    let Some((tl_l, tl_r)) = self.graph.track_bufs.get_mut(c.track) else { continue };
                    // samples of this block inside the clip
                    // (same per-sample test as audio clips: start ≤ beat < end)
                    let mut i0 = (((c.start - b0) / bps).ceil().max(0.0) as usize).min(n);
                    let mut i1 = (((c.end - b0) / bps).ceil().max(0.0) as usize).min(n);
                    while i1 > i0 && b0 + (i1 - 1) as f64 * bps >= c.end {
                        i1 -= 1;
                    }
                    while i0 < i1 && b0 + i0 as f64 * bps < c.start {
                        i0 += 1;
                    }
                    if i1 <= i0 {
                        continue;
                    }
                    self.graph.track_dirty[c.track] = true;
                    let m = i1 - i0;
                    let (bl, br) = (&mut self.comp_l[..m], &mut self.comp_r[..m]);
                    bl.fill(0.0);
                    br.fill(0.0);
                    let bt0 = b0 + i0 as f64 * bps;
                    cp.render_add(c.offset + bt0 - c.start, bps, bl, br, spb);
                    let dur = (c.end - c.start) * spb;
                    let g = 10f32.powf(c.gain / 20.0);
                    let (pl, pr) = (if c.pan > 0.0 { 1.0 - c.pan } else { 1.0 }, if c.pan < 0.0 { 1.0 + c.pan } else { 1.0 });
                    for k in 0..m {
                        let t = (bt0 + k as f64 * bps - c.start) * spb;
                        let mut env = g;
                        if c.fade_in > 0.0 && t < c.fade_in as f64 {
                            env *= (t / c.fade_in as f64).max(0.0) as f32;
                        }
                        let left = dur - t;
                        if c.fade_out > 0.0 && left < c.fade_out as f64 {
                            env *= (left / c.fade_out as f64).max(0.0) as f32;
                        }
                        tl_l[at + i0 + k] += bl[k] * env * pl;
                        tl_r[at + i0 + k] += br[k] * env * pr;
                    }
                }
                ClipSrc::Audio(a) => match c.insert {
                    None => {
                        let Some((tl_l, tl_r)) = self.graph.track_bufs.get_mut(c.track) else { continue };
                        self.graph.track_dirty[c.track] = true;
                        // seconds already spent of the clip's source at the block start: the
                        // map's integral from the source origin (the beat `c.start - c.offset`,
                        // which both halves of a split share, so the position survives splits
                        // and left-trims at any tempo); negative before that origin
                        let origin = c.start - c.offset;
                        let sec0 = if b0 < origin { -tempo.seconds_between(b0, origin) } else { tempo.seconds_between(origin, b0) };
                        crate::clipmix::mix_audio_clip(c, a, b0, bps, spb, sec0, &mut tl_l[at..at + n], &mut tl_r[at..at + n]);
                    }
                    // its own insert: past the track's insert, still muted and scaled by the track (as a routed channel)
                    Some(k) => {
                        let gain = match self.graph.tracks.get(c.track) {
                            Some(t) if t.on => t.gain,
                            _ => continue,
                        };
                        let Some(ins) = self.graph.inserts.get_mut(k) else { continue };
                        ins.dirty = true;
                        let (bl, br) = (&mut self.comp_l[..n], &mut self.comp_r[..n]);
                        bl.fill(0.0);
                        br.fill(0.0);
                        let origin = c.start - c.offset;
                        let sec0 = if b0 < origin { -tempo.seconds_between(b0, origin) } else { tempo.seconds_between(origin, b0) };
                        crate::clipmix::mix_audio_clip(c, a, b0, bps, spb, sec0, bl, br);
                        for i in 0..n {
                            ins.l[at + i] += bl[i] * gain;
                            ins.r[at + i] += br[i] * gain;
                        }
                    }
                },
            }
        }
    }
}

/// Starts a note on a channel: the voice pool for built-ins and samplers, the channel's
/// synth instance for synth channels. `gain` is level on top of the velocity (a track
/// fader the channel's routing skips).
#[allow(clippy::too_many_arguments)]
fn play(
    voices: &mut VoicePool,
    synths: &mut SynthBank,
    plugs: &mut PlugBank,
    ch: &ChanRt,
    idx: usize,
    dest: Dest,
    delay: u32,
    end: NoteEnd,
    key: u8,
    vel: f32,
    gain: f32,
    pan: f32,
    sr: f32,
) {
    if ch.kind == VoiceKind::Synth {
        if let Some(s) = synths.get(ch.id) {
            s.note_pan(delay, (end.seconds().unwrap_or_default().max(0.0) * sr) as u32, key, vel * gain, dest, pan);
        }
    } else if ch.kind == VoiceKind::Plugin {
        // the level on top goes to the instance's output, not into the velocity (a plugin's
        // velocity changes its timbre)
        if let Some(s) = plugs.get(ch.id) {
            s.note(delay, (end.seconds().unwrap_or_default().max(0.0) * sr) as u32, key, vel, dest, gain);
        }
    } else {
        voices.note(ch, idx, dest, delay, end, key, vel, gain, pan);
    }
}

/// A slide note of channel `ch`: its sounding notes glide to `key` over `len` samples. Plugin
/// instruments have no way to be told (FL Studio's slide notes are native-only too).
fn slide(voices: &mut VoicePool, synths: &mut SynthBank, ch: &ChanRt, delay: u32, key: u8, len: f32) {
    match ch.kind {
        VoiceKind::Synth => {
            if let Some(s) = synths.get(ch.id) {
                s.slide(delay, key, len.max(0.0) as u32);
            }
        }
        VoiceKind::Sample | VoiceKind::Keys | VoiceKind::MusicBox => voices.slide(ch.id, delay, key, len.max(0.0) as u32),
        VoiceKind::Plugin | VoiceKind::Click { .. } => {}
    }
}

/// Adds what the inserts of level `lv` send into their targets' send inputs: the post-fader
/// output times the send level (ramped across the block), through the send's delay line.
/// `tl`/`tr`: scratch, at least `n` long. An idle insert sends silence (its delay lines still
/// play out what they hold).
fn send_level(inserts: &mut [InsertRt], lv: usize, n: usize, tl: &mut [f32], tr: &mut [f32]) {
    for a in 1..inserts.len() {
        if inserts[a].level != lv {
            continue;
        }
        for si in 0..inserts[a].sends.len() {
            let to = inserts[a].sends[si].to;
            let Some((src, dst)) = pair_mut(inserts, a, to) else { continue };
            let idle = src.idle;
            let s = &mut src.sends[si];
            if idle && s.dly.0.is_empty() {
                s.g_cur = s.gain;
                continue;
            }
            let (g0, g1) = (s.g_cur, s.gain);
            let step = (g1 - g0) / n as f32;
            for i in 0..n {
                let g = g0 + step * (i + 1) as f32;
                (tl[i], tr[i]) = if idle { (0.0, 0.0) } else { (src.post_l[i] * g, src.post_r[i] * g) };
            }
            s.g_cur = g1;
            s.dly.0.run(&mut tl[..n]);
            s.dly.1.run(&mut tr[..n]);
            if dst.fed {
                for i in 0..n {
                    dst.sl[i] += tl[i];
                    dst.sr[i] += tr[i];
                }
            }
        }
    }
}

/// Two different inserts, mutably.
fn pair_mut(v: &mut [InsertRt], a: usize, b: usize) -> Option<(&mut InsertRt, &mut InsertRt)> {
    if a == b || a >= v.len() || b >= v.len() {
        return None;
    }
    if a < b {
        let (x, y) = v.split_at_mut(b);
        Some((&mut x[a], &mut y[0]))
    } else {
        let (x, y) = v.split_at_mut(a);
        Some((&mut y[0], &mut x[b]))
    }
}

/// One insert's turn in a block: silence gate, effect chain, fader/pan, PDC delay. Leaves the
/// insert's output in `ins.l`/`ins.r` (or `ins.idle` set: it contributes nothing).
/// `aligned`: the PDC delay is in the path (see `InsertRt::pdc_on`): while playing, and
/// always in an offline render (its tail after the end still needs the compensation).
#[allow(clippy::too_many_arguments)]
fn process_insert(
    ins: &mut InsertRt,
    k: usize,
    n: usize,
    ctx: &ProcessCtx,
    aligned: bool,
    enabled: bool,
    watch: &[Id],
    taps: &mut Taps,
    shared: &Shared,
    keys: &[Vec<f32>],
) {
    // also set here: offline renders run chains on worker threads, each with its own float mode
    let _no_denormals = crate::processor::NoDenormals::new();
    let gate = gate(ins, n, enabled, watch);
    ins.idle = gate == Gate::Idle;
    if ins.idle {
        // no signal in, nothing left in the effects or the delay line: nothing out
        rms_toward_silence(shared, k, n, ctx.sample_rate);
        ins.g_cur = if ins.on { ins.gain } else { 0.0 };
        return;
    }
    // the chain, the fader or the PDC line writes into the buffer this block
    ins.dirty = true;
    if gate == Gate::Run {
        run_chain(ins, n, ctx, watch, taps, shared, keys);
    }
    // stereo width: M/S side gain, ramped across the block; exactly 1 is a bit-exact bypass
    if gate == Gate::Run && (ins.width != 1.0 || ins.w_cur != 1.0) {
        let w0 = ins.w_cur;
        let step = (ins.width - w0) / n as f32;
        for i in 0..n {
            let w = if i + 1 == n { ins.width } else { w0 + step * (i + 1) as f32 };
            let (m, s) = ((ins.l[i] + ins.r[i]) * 0.5, (ins.l[i] - ins.r[i]) * 0.5 * w);
            ins.l[i] = m + s;
            ins.r[i] = m - s;
        }
    }
    ins.w_cur = ins.width;
    // fader + pan, smoothed across the block (a skipped chain outputs zeros)
    let target = if ins.on { ins.gain } else { 0.0 };
    if gate == Gate::Run {
        let (gl, gr) = (if ins.pan > 0.0 { 1.0 - ins.pan } else { 1.0 }, if ins.pan < 0.0 { 1.0 + ins.pan } else { 1.0 });
        let g0 = ins.g_cur;
        let step = (target - g0) / n as f32;
        let (mut pl, mut pr) = (0f32, 0f32);
        let (mut sql, mut sqr) = (0f32, 0f32);
        for i in 0..n {
            let gg = g0 + step * (i + 1) as f32;
            let (l, r) = (ins.l[i] * (gg * gl), ins.r[i] * (gg * gr));
            ins.l[i] = l;
            ins.r[i] = r;
            pl = pl.max(l.abs());
            pr = pr.max(r.abs());
            sql += l * l;
            sqr += r * r;
        }
        if k < MAX_INSERTS {
            fmax(&shared.meters[k].0, pl);
            fmax(&shared.meters[k].1, pr);
            // RMS ballistics: a one-pole on the block mean-square (bilinear coefficient,
            // allocation-free like the peak above)
            let a = {
                let bt = n as f32 / ctx.sample_rate.max(1.0);
                bt / (RMS_TAU + bt)
            };
            let (ql, qr) = (&shared.rms_sq[k].0, &shared.rms_sq[k].1);
            let sl = fget(ql);
            ql.store((sl + a * (sql / n as f32 - sl)).to_bits(), Relaxed);
            let sr = fget(qr);
            qr.store((sr + a * (sqr / n as f32 - sr)).to_bits(), Relaxed);
        }
    }
    ins.g_cur = target;
    if gate == Gate::Skip {
        // parked and silent: the fader block above only runs on Gate::Run, so the envelope
        // is advanced here instead — a finished sound decays during playback too
        rms_toward_silence(shared, k, n, ctx.sample_rate);
    }
    if ins.want_post {
        ins.post_l[..n].copy_from_slice(&ins.l[..n]);
        ins.post_r[..n].copy_from_slice(&ins.r[..n]);
    }
    if !ins.pdc_l.is_empty() && !ins.low_lat && (aligned || ins.pdc_on) {
        let d = ins.pdc_l.len();
        // a stop switches from delayed to direct output: crossfade across this block instead of
        // jumping (tails still ringing would click). A start switches at once: the line is empty
        // then, and what plays first is the pre-roll, not heard.
        let (from, to) = (if ins.pdc_on && !aligned { 1.0 } else { 0.0 }, if aligned { 1.0 } else { 0.0 });
        let from = if aligned { 1.0 } else { from };
        let step = (to - from) / n as f32;
        for i in 0..n {
            let w = ins.pdc_w;
            let (a, b) = (ins.pdc_l[w], ins.pdc_r[w]);
            ins.pdc_l[w] = ins.l[i];
            ins.pdc_r[w] = ins.r[i];
            let k = if from == to { to } else { from + step * (i + 1) as f32 };
            ins.l[i] = a * k + ins.l[i] * (1.0 - k);
            ins.r[i] = b * k + ins.r[i] * (1.0 - k);
            ins.pdc_w = if w + 1 == d { 0 } else { w + 1 };
        }
        if !aligned {
            // stopped: the line restarts empty at the next play (bounded: the line's length, once per stop)
            ins.pdc_l.fill(0.0);
            ins.pdc_r.fill(0.0);
            ins.pdc_w = 0;
        }
        ins.pdc_on = aligned;
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Gate {
    /// Process the chain.
    Run,
    /// The chain is parked (silent input, tails over): skip it, the PDC line may still be draining.
    Skip,
    /// Parked and the PDC line is empty too: the insert contributes nothing.
    Idle,
}

/// Silence skipping. An insert whose input is exact digital silence for longer than the
/// tail of its chain (every effect's ring-down, summed, plus the dry-path delays) puts out
/// silence whether or not the effects run, so they are settled once (`Processor::park`)
/// and then skipped until the input is non-silent again. Chains with an effect of unknown
/// tail (`tail_samples() == None`, e.g. hosted plugins) or a watched effect never skip.
fn gate(ins: &mut InsertRt, n: usize, enabled: bool, watch: &[Id]) -> Gate {
    if !enabled {
        return Gate::Run;
    }
    // scanning the full input of every insert every block is O(inserts × block) at any project
    // size: while nothing wrote into the buffer it is known zeros, so only a written one (the
    // `dirty` writers, see [`InsertRt`]) has to be scanned at all
    let silent = if ins.dirty { ins.l[..n].iter().all(|&x| x == 0.0) && ins.r[..n].iter().all(|&x| x == 0.0) } else { true };
    if !silent {
        ins.quiet = 0;
        ins.parked = false;
        return Gate::Run;
    }
    // silence that has already passed *before* this block: whatever rings on into the block
    // (an effect tail, a PDC line) still has to be rendered
    let before = ins.quiet;
    ins.quiet = ins.quiet.saturating_add(n);
    if !ins.parked {
        let mut tail = 0usize;
        for s in ins.fx.iter() {
            if !watch.is_empty() && watch.contains(&s.id) {
                return Gate::Run;
            }
            if s.bypass {
                // a bypass ramp-out — and the dry handoff after it — is still audible: the
                // chain keeps running until both fades settle, whatever the tails say. The
                // flip may land after the silence began, so the elapsed quiet does not cover
                // the fade; parking here would freeze it mid-ramp and cut the wet (or the
                // still-late dry) at a block boundary. run_chain only advances a slot's fades
                // where it runs the slot at all (low-latency monitoring skips delayed slots),
                // so a fade that cannot advance must not hold the chain awake either.
                let delayed = !s.dly_l.is_empty();
                let fading = (s.fade > 0.0 && s.proc.is_some()) || (s.dly_fade > 0.0 && delayed);
                if fading && (!ins.low_lat || !delayed) {
                    return Gate::Run;
                }
                continue;
            }
            tail = tail.saturating_add(s.dly_l.len());
            if s.mix > 0.0005 {
                if let Some(p) = s.proc.as_ref() {
                    match p.tail_samples() {
                        Some(t) => tail = tail.saturating_add(t),
                        None => return Gate::Run,
                    }
                }
            }
        }
        if before < tail {
            return Gate::Run;
        }
        for s in ins.fx.iter_mut() {
            if let Some(p) = s.proc.as_mut() {
                p.park();
            }
        }
        ins.parked = true;
        ins.idle_at = tail.saturating_add(ins.pdc_l.len());
    }
    if before >= ins.idle_at {
        Gate::Idle
    } else {
        Gate::Skip
    }
}

fn run_chain(ins: &mut InsertRt, n: usize, ctx: &ProcessCtx, watch: &[Id], taps: &mut Taps, shared: &Shared, keys: &[Vec<f32>]) {
    let low_lat = ins.low_lat;
    // bypass declick: the wet contribution ramps over ~5 ms in either direction, so flipping
    // bypass never cuts a ringing tail (or a fed delay line) in one sample
    let declick = 1.0 / (0.005 * ctx.sample_rate);
    for slot in ins.fx.iter_mut() {
        let delayed = !slot.dly_l.is_empty();
        if low_lat && delayed {
            continue; // low-latency monitoring: look-ahead effects are bypassed
        }
        let w = watch.iter().position(|&id| id == slot.id);
        if let Some(w) = w {
            push_tap(&mut taps.input[w], &ins.l[..n], &ins.r[..n]);
        }
        // the wet path runs while it is audible or still ramping out: a bypassed slot whose
        // fade has reached 0 costs nothing again
        let fading = (!slot.bypass && slot.mix > 0.0005) || (slot.bypass && slot.fade > 0.0);
        // the wet is gone, but the dry path still sits on the old latency: hand it back in a
        // second declick (dropping the delay in one step would click with a phase jump)
        let releasing = slot.bypass && slot.fade <= 0.0 && slot.dly_fade > 0.0 && delayed;
        if !slot.bypass && slot.mix <= 0.0005 && delayed {
            // fully dry: still late by the latency PDC is compensating for
            slot.delay_dry(&mut ins.l[..n], &mut ins.r[..n]);
        } else if releasing {
            ins.dry_l[..n].copy_from_slice(&ins.l[..n]);
            ins.dry_r[..n].copy_from_slice(&ins.r[..n]);
            slot.delay_dry(&mut ins.l[..n], &mut ins.r[..n]);
            let mut w = slot.dly_fade;
            for i in 0..n {
                w -= declick;
                if w < 0.0 {
                    w = 0.0;
                }
                ins.l[i] += (ins.dry_l[i] - ins.l[i]) * (1.0 - w);
                ins.r[i] += (ins.dry_r[i] - ins.r[i]) * (1.0 - w);
            }
            slot.dly_fade = w;
            if w == 0.0 {
                slot.clear_delay();
            }
        } else if fading {
            if let Some(p) = slot.proc.as_mut() {
                let mix = slot.mix.min(1.0);
                let mut g = slot.fade;
                let down = slot.bypass;
                // the ramp must run whenever the wet scale is not settled: a bypass flip at
                // full Mix arrives with g == 1.0 and still has to ramp down to dry
                let blending = mix < 0.9995 || g < 0.9995 || down;
                if blending || delayed {
                    ins.dry_l[..n].copy_from_slice(&ins.l[..n]);
                    ins.dry_r[..n].copy_from_slice(&ins.r[..n]);
                }
                match slot.key.and_then(|k| keys.get(k)).filter(|key| key.len() >= n) {
                    Some(key) => p.process_keyed(&mut ins.l[..n], &mut ins.r[..n], &key[..n], ctx),
                    None => p.process(&mut ins.l[..n], &mut ins.r[..n], ctx),
                }
                // a misbehaving (hosted) effect must not poison the effects after it and the
                // mix: a filter fed one NaN stays NaN for good
                finite_or_silent(&mut ins.l[..n]);
                finite_or_silent(&mut ins.r[..n]);
                if delayed {
                    // the line runs at every Mix so lowering it never plays stale audio
                    slot.delay_dry(&mut ins.dry_l[..n], &mut ins.dry_r[..n]);
                }
                if blending {
                    for i in 0..n {
                        if down {
                            g -= declick;
                            if g < 0.0 {
                                g = 0.0;
                            }
                        } else {
                            g += declick;
                            if g > 1.0 {
                                g = 1.0;
                            }
                        }
                        let wet = mix * g;
                        ins.l[i] = ins.dry_l[i] + (ins.l[i] - ins.dry_l[i]) * wet;
                        ins.r[i] = ins.dry_r[i] + (ins.r[i] - ins.dry_r[i]) * wet;
                    }
                }
                slot.fade = g;
            }
        }
        if let Some(w) = w {
            let wet = if slot.bypass { None } else { slot.proc.as_ref().and_then(|p| p.wet_tap()) };
            match wet {
                Some(wet) if !wet.is_empty() => push_stereo(&mut taps.output[w], wet, wet),
                _ => push_stereo(&mut taps.output[w], &ins.l[..n], &ins.r[..n]),
            }
            let gr = if slot.bypass { 0.0 } else { slot.proc.as_ref().map(|p| p.gain_reduction_db()).unwrap_or(0.0) };
            fset(&shared.gr[w], gr);
            let mut m = [0f32; METERS];
            if let Some(p) = slot.proc.as_ref() {
                p.meters(&mut m);
            }
            for (a, v) in shared.fx_meters[w].iter().zip(m) {
                fset(a, v);
            }
        }
    }
}

fn push_tap(p: &mut rtrb::Producer<f32>, l: &[f32], r: &[f32]) {
    if p.slots() < l.len() {
        return;
    }
    for i in 0..l.len() {
        let _ = p.push((l[i] + r[i]) * 0.5);
    }
}

/// The output tap is stereo (interleaved L, R), for the windows that draw the stereo field.
fn push_stereo(p: &mut rtrb::Producer<f32>, l: &[f32], r: &[f32]) {
    let n = l.len().min(r.len());
    if p.slots() < 2 * n {
        return;
    }
    for i in 0..n {
        let _ = p.push(l[i]);
        let _ = p.push(r[i]);
    }
}

fn slot(g: &mut Graph, fx: Id) -> Option<&mut FxSlot> {
    g.inserts.iter_mut().flat_map(|i| i.fx.iter_mut()).find(|s| s.id == fx)
}

/// The Music Box knobs a [`TargetRt`] can drive (they carry only under a live Drive).
fn is_mb_target(t: TargetRt) -> bool {
    matches!(
        t,
        TargetRt::MbRing(_)
            | TargetRt::MbBrightness(_)
            | TargetRt::MbBody(_)
            | TargetRt::MbMechanical(_)
            | TargetRt::MbSpread(_)
            | TargetRt::MbRelease(_)
    )
}

/// Writes the Music Box knob `t` drives (Release is stored in seconds, mapped over its
/// ms range like [`TargetRt::KeysRelease`] over its own).
fn mb_set(ch: &mut ChanRt, t: &TargetRt, v: f32) {
    match t {
        TargetRt::MbRing(_) => ch.mb_ring = v,
        TargetRt::MbBrightness(_) => ch.mb_brightness = v,
        TargetRt::MbBody(_) => ch.mb_body = v,
        TargetRt::MbMechanical(_) => ch.mb_mechanical = v,
        TargetRt::MbSpread(_) => ch.mb_spread = v,
        TargetRt::MbRelease(_) => {
            let (lo, hi, _) = crate::musicbox::RELEASE_MS;
            ch.mb_release = lo * (hi / lo).powf(v) / 1000.0;
        }
        _ => {}
    }
}

/// A new timeline is built from the project's static values: the channels and clips an
/// automation drives keep the value they were playing (the next block glides from there to the
/// automated one; jumping back to the static value for a block was an audible blip on every edit
/// during playback). Allocation-free; quadratic only in the number of automations.
fn carry_automated(new: &mut Timeline, old: &Timeline) {
    for a in new.autos.iter() {
        match a.target {
            TargetRt::ChanVol(i)
            | TargetRt::ChanPan(i)
            | TargetRt::KeysRelease(i)
            | TargetRt::KeysDynamics(i)
            | TargetRt::KeysKnob(i, _)
            | TargetRt::MbRing(i)
            | TargetRt::MbBrightness(i)
            | TargetRt::MbBody(i)
            | TargetRt::MbMechanical(i)
            | TargetRt::MbSpread(i)
            | TargetRt::MbRelease(i) => {
                let Some(c) = new.chans.get_mut(i) else { continue };
                // a Music Box envelope with no clips drives nothing: carrying the old runtime
                // value here would keep overriding a manual knob edit on every rebuild (only a
                // Drive — automation that actually plays — owns the runtime value)
                if is_mb_target(a.target) && !new.drives.iter().any(|d| d.target == a.target) {
                    continue;
                }
                let Some(o) = old.chans.iter().find(|o| o.id == c.id) else { continue };
                match a.target {
                    TargetRt::ChanVol(_) => (c.gain, c.gain0) = (o.gain, o.gain0),
                    TargetRt::ChanPan(_) => (c.pan, c.pan0) = (o.pan, o.pan0),
                    TargetRt::KeysRelease(_) => c.keys_release = o.keys_release,
                    TargetRt::KeysKnob(_, k) => c.keys_knobs.carry(&o.keys_knobs, k),
                    TargetRt::KeysDynamics(_) => c.keys_dynamics = o.keys_dynamics,
                    TargetRt::MbRing(_) => c.mb_ring = o.mb_ring,
                    TargetRt::MbBrightness(_) => c.mb_brightness = o.mb_brightness,
                    TargetRt::MbBody(_) => c.mb_body = o.mb_body,
                    TargetRt::MbMechanical(_) => c.mb_mechanical = o.mb_mechanical,
                    TargetRt::MbSpread(_) => c.mb_spread = o.mb_spread,
                    TargetRt::MbRelease(_) => c.mb_release = o.mb_release,
                    // a new knob forgotten in this match carries nothing (it must not land in
                    // some unrelated field, which a catch-all write would do)
                    _ => {}
                }
            }
            TargetRt::ClipGain(k) | TargetRt::ClipPan(k) => {
                let Some(id) = new.clips.get(k).map(|c| c.id) else { continue };
                let found = old.autos.iter().find_map(|oa| match oa.target {
                    TargetRt::ClipGain(j) | TargetRt::ClipPan(j) => old.clips.get(j).filter(|c| c.id == id),
                    _ => None,
                });
                let Some(o) = found else { continue };
                let c = &mut new.clips[k];
                if matches!(a.target, TargetRt::ClipGain(_)) {
                    (c.gain, c.gain0) = (o.gain, o.gain0);
                } else {
                    (c.pan, c.pan0) = (o.pan, o.pan0);
                }
            }
            _ => {}
        }
    }
}

/// The value a target's automation clips give it at `beat` (FL Studio / Ableton / Bitwig): the
/// clip under the playhead (the latest-starting one where clips overlap); between clips, where
/// the last one before ended; before the first clip, where that clip begins. So the value never
/// depends on what played before (a jump back to the song start used to keep the last pass's
/// value or the static one until the first clip was reached).
fn drive_value(tl: &Timeline, d: &Drive, beat: f64) -> Option<f32> {
    let env_at = |ci: usize, t: f64| {
        let c = &tl.clips[ci];
        let ClipSrc::Auto(ai) = c.src else { return None };
        tl.autos.get(ai)?.env.value_at(t - c.start + c.offset)
    };
    let mut covering = None;
    let mut ended: Option<usize> = None;
    for &ci in &d.clips {
        let c = &tl.clips[ci];
        if c.start > beat {
            break;
        }
        if beat < c.end {
            covering = Some(ci);
        } else if ended.is_none_or(|e| c.end >= tl.clips[e].end) {
            ended = Some(ci);
        }
    }
    if let Some(ci) = covering {
        return env_at(ci, beat);
    }
    if let Some(ci) = ended {
        return env_at(ci, tl.clips[ci].end);
    }
    let &first = d.clips.first()?;
    env_at(first, tl.clips[first].start)
}

/// Moves automated parameters to their value at `beat`. Allocation-free.
fn apply_automation(tl: &mut Timeline, g: &mut Graph, synths: &mut crate::poly::SynthBank, beat: f64) {
    for di in 0..tl.drives.len() {
        let Some(v) = drive_value(tl, &tl.drives[di], beat) else { continue };
        write_target(tl, g, synths, tl.drives[di].target, v);
    }
}

/// Writes one target in the normalized envelope domain (0..1 over the parameter's own
/// range) — the one place a target kind's units live, shared by the automation envelopes
/// and the learned MIDI CC bindings. Allocation-free.
fn write_target(tl: &mut Timeline, g: &mut Graph, synths: &mut crate::poly::SynthBank, target: TargetRt, v: f32) {
    match target {
        TargetRt::Param { fx, idx, min, max, log } => {
            if let Some(s) = slot(g, fx) {
                let x = if log { min * (max / min).powf(v) } else { min + (max - min) * v };
                if let Some(pb) = s.params.as_mut() {
                    if (pb.values[idx] - x).abs() > 1e-6 * x.abs().max(1.0) {
                        pb.values[idx] = x;
                        let pb = *pb;
                        if let Some(p) = s.proc.as_mut() {
                            p.set_params(&pb);
                        }
                    }
                }
            }
        }
        TargetRt::Band { fx, band, field } => {
            if let Some(s) = slot(g, fx) {
                if let Some(pb) = s.params.as_mut() {
                    let b = &mut pb.bands[band];
                    let x = match field {
                        0 => 20.0 * 1000f32.powf(v),
                        1 => -30.0 + 60.0 * v,
                        _ => 0.1 * 180f32.powf(v),
                    };
                    let cur = match field {
                        0 => &mut b.f,
                        1 => &mut b.g,
                        _ => &mut b.q,
                    };
                    if (*cur - x).abs() > 1e-4 {
                        *cur = x;
                        let pb = *pb;
                        if let Some(p) = s.proc.as_mut() {
                            p.set_params(&pb);
                        }
                    }
                }
            }
        }
        TargetRt::Mix { fx } => {
            if let Some(s) = slot(g, fx) {
                s.mix = v;
            }
        }
        TargetRt::PluginParam { fx, param_id } => {
            if let Some(s) = slot(g, fx) {
                if let Some(p) = s.proc.as_mut() {
                    p.set_plugin_param(param_id, v.clamp(0.0, 1.0));
                }
            }
        }
        TargetRt::InsVol(i) => {
            if let Some(ins) = g.inserts.get_mut(i) {
                ins.gain = crate::model::fader_gain(v);
            }
        }
        TargetRt::InsPan(i) => {
            if let Some(ins) = g.inserts.get_mut(i) {
                ins.pan = v * 2.0 - 1.0;
            }
        }
        TargetRt::TrackVol(i) => {
            if let Some(t) = g.tracks.get_mut(i) {
                t.gain = crate::model::fader_gain(v);
            }
        }
        TargetRt::ChanVol(i) => {
            if let Some(ch) = tl.chans.get_mut(i) {
                ch.gain = crate::model::fader_gain(v) / crate::model::fader_gain(crate::model::VOL_UNITY);
            }
        }
        TargetRt::ChanPan(i) => {
            if let Some(ch) = tl.chans.get_mut(i) {
                ch.pan = v * 2.0 - 1.0;
            }
        }
        TargetRt::Synth { chan, idx, min, max, log, choice } => {
            if let Some(s) = synths.get(chan) {
                let x = if log { min * (max / min).powf(v) } else { min + (max - min) * v };
                s.set_param(idx, if choice { x.round() } else { x });
            }
        }
        TargetRt::KeysRelease(i) => {
            if let Some(ch) = tl.chans.get_mut(i) {
                let (lo, hi) = crate::keys::RELEASE_MS;
                ch.keys_release = lo * (hi / lo).powf(v) / 1000.0;
            }
        }
        TargetRt::KeysDynamics(i) => {
            if let Some(ch) = tl.chans.get_mut(i) {
                ch.keys_dynamics = v;
            }
        }
        TargetRt::KeysKnob(i, k) => {
            if let Some(ch) = tl.chans.get_mut(i) {
                ch.keys_knobs.set(k, v);
            }
        }
        TargetRt::MbRing(i)
        | TargetRt::MbBrightness(i)
        | TargetRt::MbBody(i)
        | TargetRt::MbMechanical(i)
        | TargetRt::MbSpread(i)
        | TargetRt::MbRelease(i) => {
            if let Some(ch) = tl.chans.get_mut(i) {
                mb_set(ch, &target, v);
            }
        }
        TargetRt::ClipGain(k) => {
            if let Some(cl) = tl.clips.get_mut(k) {
                cl.gain = CLIP_GAIN_DB.0 + (CLIP_GAIN_DB.1 - CLIP_GAIN_DB.0) * v;
            }
        }
        TargetRt::ClipPan(k) => {
            if let Some(cl) = tl.clips.get_mut(k) {
                cl.pan = v * 2.0 - 1.0;
            }
        }
    }
}

/// Smooths a learned CC's value into its target (FL Studio's smoothing): a one-pole glide
/// toward the mapped position, written through the same seam automation uses. Runs every
/// block whether or not the transport plays; allocation-free.
fn apply_cc(
    tl: &mut Timeline,
    g: &mut Graph,
    synths: &mut crate::poly::SynthBank,
    state: &mut [CcState],
    n: usize,
    sr: f32,
    beat: Option<f64>,
) {
    if tl.ccs.is_empty() {
        return;
    }
    // one-pole coefficient for a ~30 ms glide over this block
    let k = 1.0 - (-(n as f32) / (sr * CC_GLIDE_S)).exp();
    for i in 0..tl.ccs.len() {
        let m = &tl.ccs[i];
        let Some(target) = m.target else { continue };
        let st = &mut state[m.binding.cc as usize];
        if !st.active {
            continue;
        }
        st.glide += (st.target - st.glide) * k;
        if (st.target - st.glide).abs() < 2e-3 {
            // snap, but stay active: the controller keeps writing its value every block,
            // so its position survives envelopes (overwritten per block while they run)
            // and reasserts the parameter the moment playback stops
            st.glide = st.target;
        }
        let automated = beat.zip(m.drive).is_some_and(|(beat, i)| drive_value(tl, &tl.drives[i], beat).is_some());
        if !automated {
            write_target(tl, g, synths, target, st.glide);
        }
    }
}

/// Time constant of the CC glide's one-pole, seconds (a move lands well within ~0.2 s:
/// the pass holds at its target from there on).
const CC_GLIDE_S: f32 = 0.03;

/// The range an audio clip's gain automation spans, dB (the sample editor's VOL knob).
pub const CLIP_GAIN_DB: (f32, f32) = (-24.0, 12.0);

/// The part of a pattern `len` beats long that its loop preview plays: `range` kept inside the
/// pattern, or the whole pattern when there is none or it is too short to loop (< 1/64 beat).
pub(crate) fn loop_span(range: Option<(f64, f64)>, len: f64) -> (f64, f64) {
    match range {
        Some((a, b)) if a.is_finite() && b.is_finite() => {
            let (a, b) = (a.min(b).clamp(0.0, len), a.max(b).clamp(0.0, len));
            if b - a >= 1.0 / 64.0 {
                (a, b)
            } else {
                (0.0, len)
            }
        }
        _ => (0.0, len),
    }
}

#[cfg(test)]
mod underrun_tests {
    use super::*;

    #[test]
    fn only_a_callback_slower_than_its_audio_misses_the_deadline() {
        let period = 256.0 / 48000.0; // 5.3 ms
        assert!(!missed_deadline(0.0, period));
        assert!(!missed_deadline(period * 0.99, period));
        assert!(!missed_deadline(period, period));
        assert!(missed_deadline(period * 1.01, period));
    }

    #[test]
    fn underruns_only_count_up() {
        let s = Shared::new();
        assert_eq!(s.underruns(), 0);
        s.add_underrun();
        s.add_underrun();
        assert_eq!(s.underruns(), 2);
    }
}
