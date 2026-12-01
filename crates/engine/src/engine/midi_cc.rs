//! Static pickup positions for project parameters. Compare the project values, not the
//! runtime values changed by MIDI and automation, so unrelated edits leave the glide alone.

use super::*;

pub(super) fn sync_manual_values(c: &mut Core) {
    let mut present = [false; 128];
    let mut changes = [None; 128];
    for map in c.project.cc_maps.iter().filter(|m| m.enabled && m.cc < 128) {
        let cc = map.cc as usize;
        let Some(value) = project_value(&c.project, &map.target).filter(|v| v.is_finite()) else { continue };
        present[cc] = true;
        let previous = &mut c.cc_manual_values[cc];
        if let Some((old, before)) = previous.as_mut().filter(|(old, _)| old == map) {
            if *before == value {
                continue;
            }
            *before = value;
            changes[cc] = Some(value);
            c.cc_anchors[cc] = Some(CcAnchor { id: old.id, target: old.target.clone(), min: old.min, max: old.max, value });
        } else {
            *previous = Some((map.clone(), value));
            continue;
        }
    }
    for (cc, present) in present.into_iter().enumerate() {
        if !present {
            c.cc_manual_values[cc] = None;
        }
        if let Some(value) = changes[cc] {
            send(c, Cmd::CcManual { cc: cc as u8, value });
        }
    }
}

fn project_value(p: &Project, target: &AutoTarget) -> Option<f32> {
    use crate::{keys, musicbox, poly::params};
    let lin = |x: f32, lo: f32, hi: f32| ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
    let log = |x: f32, lo: f32, hi: f32| (x.clamp(lo, hi) / lo).ln() / (hi / lo).ln();
    let range = |x, (lo, hi, _)| lin(x, lo, hi);
    let pan = |x: f32| (x + 1.0) * 0.5;
    let channel = |id| p.channels.iter().find(|c| c.id == id);
    let clip = |id| p.clips.iter().find(|c| c.id == id && c.kind == ClipKind::Audio);
    Some(
        match target {
            AutoTarget::InsertVol { id } => p.insert(*id)?.vol,
            AutoTarget::InsertPan { id } => pan(p.insert(*id)?.pan),
            AutoTarget::TrackVol { id } => p.tracks.iter().find(|t| t.id == *id)?.vol,
            AutoTarget::ChanVol { id } => channel(*id)?.vol,
            AutoTarget::ChanPan { id } => pan(channel(*id)?.pan),
            AutoTarget::ClipGain { id } => lin(clip(*id)?.gain, CLIP_GAIN_DB.0, CLIP_GAIN_DB.1),
            AutoTarget::ClipPan { id } => pan(clip(*id)?.pan),
            AutoTarget::Mix { fx_id } => p.find_fx(*fx_id)?.1.mix,
            AutoTarget::Fx { fx_id, .. } => {
                let f = p.find_fx(*fx_id)?.1;
                let block = crate::catalog::param_block(f);
                match graph::resolve_target(p, target)? {
                    TargetRt::Param { idx, min, max, log: true, .. } => log(block.values[idx], min, max),
                    TargetRt::Param { idx, min, max, .. } => lin(block.values[idx], min, max),
                    TargetRt::Band { band, field, .. } => {
                        let b = f.bands.as_ref()?.get(band)?;
                        match field {
                            0 => log(b.f as f32, 20.0, 20000.0),
                            1 => lin(b.g as f32, -30.0, 30.0),
                            _ => log(b.q as f32, 0.1, 18.0),
                        }
                    }
                    _ => return None,
                }
            }
            AutoTarget::Synth { chan_id, param } => {
                let idx = params::index_of(param)?;
                let patch = match &channel(*chan_id)?.src {
                    ChannelSrc::Synth { synth } if !params::is_layer(idx) => params::resolve(synth),
                    ChannelSrc::Hybrid { hybrid } => params::resolve_hybrid(hybrid),
                    _ => return None,
                };
                let d = &params::PARAMS[idx];
                if d.log {
                    log(patch[idx], d.min as f32, d.max as f32)
                } else {
                    lin(patch[idx], d.min as f32, d.max as f32)
                }
            }
            AutoTarget::Keys { chan_id, param } => {
                let ChannelSrc::Keys { keys: k } = &channel(*chan_id)?.src else { return None };
                match param.as_str() {
                    "release" => log(k.release.unwrap_or(350.0), keys::RELEASE_MS.0, keys::RELEASE_MS.1),
                    "dynamics" => range(k.dynamics, keys::DYNAMICS),
                    "attack" => log(k.attack, 1.0, keys::ATTACK_MS.1),
                    "tone" => range(k.tone, keys::TONE),
                    "width" => range(k.width, keys::WIDTH),
                    "tune" => range(k.tune, keys::TUNE),
                    "noise" => range(k.noise, keys::NOISE),
                    _ => return None,
                }
            }
            AutoTarget::MusicBox { chan_id, param } => {
                let ChannelSrc::MusicBox { music_box: m } = &channel(*chan_id)?.src else { return None };
                match param.as_str() {
                    "release" => log(m.release, musicbox::RELEASE_MS.0, musicbox::RELEASE_MS.1),
                    "ring" => range(m.ring, musicbox::RING),
                    "brightness" => range(m.brightness, musicbox::BRIGHTNESS),
                    "body" => range(m.body, musicbox::BODY),
                    "mechanical" => range(m.mechanical, musicbox::MECHANICAL),
                    "spread" => range(m.spread, musicbox::SPREAD),
                    _ => return None,
                }
            }
            AutoTarget::Plugin { .. } => return None,
        }
        .clamp(0.0, 1.0),
    )
}
