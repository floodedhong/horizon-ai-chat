//! First-person view-frustum snapshot.
//!
//! The snapshot answers "what can this player see right now from their eyes,
//! inside their look direction?" using server-side world data only:
//! * Entities: AABB samples checked against the custom FOV cone and occluded by
//!   opaque blocks (`block_state_solid_render == true`).
//! * Blocks: a fixed ray grid (columns x rows) inside the FOV cone; each ray
//!   walks voxels (DDA) until the first opaque block. Transparent/non-full
//!   blocks (glass, leaves, slabs, stairs...) are optionally recorded and the
//!   ray continues through them.
//!
//! This deliberately does not rely on any client-side renderer state (name
//! tag visibility, FOV slider, particle culling, etc.).

use std::collections::BTreeMap;
use std::fmt::Write as _;

use mod_api::{Host, HostBlockStates, Identifier, LevelRef, PlayerRef};

use crate::config::Config;
use crate::json::{push_json_bool, push_json_number, push_json_string};

const ENTITY_FOV_MARGIN_DEG: f64 = 2.0;
const ENTITY_SAMPLE_COUNT: usize = 10;
const OCCLUSION_EPS: f64 = 0.05;
const RAY_EPS: f64 = 1e-6;

#[derive(Clone, Debug)]
pub struct EntityRec {
    pub type_id: String,
    pub name: String,
    pub distance: f64,
    pub direction: &'static str,
    pub angle_h: f64,
    pub angle_v: f64,
    pub pos: [f64; 3],
}

#[derive(Clone, Debug)]
pub struct BlockRec {
    pub id: String,
    pub pos: [i32; 3],
    pub distance: f64,
    pub direction: &'static str,
}

#[derive(Clone, Debug)]
pub struct FrustumSnapshot {
    pub available: bool,
    pub dimension: String,
    pub eye: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub horizontal_fov: f64,
    pub vertical_fov: f64,
    pub max_distance: f64,
    pub entities: Vec<EntityRec>,
    pub blocks: Vec<BlockRec>,
    pub transparent_blocks: Vec<BlockRec>,
    pub truncated: bool,
    pub summary: String,
}

impl FrustumSnapshot {
    pub fn unavailable(cfg: &Config, reason: &str) -> Self {
        Self {
            available: false,
            dimension: String::new(),
            eye: [0.0; 3],
            yaw: 0.0,
            pitch: 0.0,
            horizontal_fov: cfg.horizontal_fov,
            vertical_fov: cfg.vertical_fov,
            max_distance: cfg.snapshot_max_distance,
            entities: Vec::new(),
            blocks: Vec::new(),
            transparent_blocks: Vec::new(),
            truncated: false,
            summary: format!("快照不可用：{reason}"),
        }
    }

    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(2048);
        out.push('{');
        out.push_str("\"available\":");
        push_json_bool(&mut out, self.available);
        out.push_str(",\"dimension\":");
        push_json_string(&mut out, &self.dimension);
        out.push_str(",\"eye\":[");
        push_json_number(&mut out, self.eye[0]);
        out.push(',');
        push_json_number(&mut out, self.eye[1]);
        out.push(',');
        push_json_number(&mut out, self.eye[2]);
        out.push_str("],\"yaw\":");
        push_json_number(&mut out, self.yaw as f64);
        out.push_str(",\"pitch\":");
        push_json_number(&mut out, self.pitch as f64);
        out.push_str(",\"horizontal_fov\":");
        push_json_number(&mut out, self.horizontal_fov);
        out.push_str(",\"vertical_fov\":");
        push_json_number(&mut out, self.vertical_fov);
        out.push_str(",\"max_distance\":");
        push_json_number(&mut out, self.max_distance);

        out.push_str(",\"entities\":[");
        for (i, e) in self.entities.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str("{\"type\":");
            push_json_string(&mut out, &e.type_id);
            out.push_str(",\"name\":");
            push_json_string(&mut out, &e.name);
            out.push_str(",\"distance\":");
            push_json_number(&mut out, e.distance);
            out.push_str(",\"direction\":");
            push_json_string(&mut out, e.direction);
            out.push_str(",\"angle_h\":");
            push_json_number(&mut out, e.angle_h);
            out.push_str(",\"angle_v\":");
            push_json_number(&mut out, e.angle_v);
            out.push_str(",\"position\":[");
            push_json_number(&mut out, e.pos[0]);
            out.push(',');
            push_json_number(&mut out, e.pos[1]);
            out.push(',');
            push_json_number(&mut out, e.pos[2]);
            out.push_str("]}");
        }

        out.push_str("],\"blocks\":[");
        write_blocks_json(&mut out, &self.blocks);

        out.push_str("],\"transparent_blocks\":[");
        write_blocks_json(&mut out, &self.transparent_blocks);

        out.push_str("],\"truncated\":");
        push_json_bool(&mut out, self.truncated);
        out.push_str(",\"summary\":");
        push_json_string(&mut out, &self.summary);
        out.push('}');
        out
    }
}

fn write_blocks_json(out: &mut String, blocks: &[BlockRec]) {
    for (i, b) in blocks.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str("{\"id\":");
        push_json_string(out, &b.id);
        out.push_str(",\"position\":[");
        let _ = write!(out, "{},{},{}", b.pos[0], b.pos[1], b.pos[2]);
        out.push_str("],\"distance\":");
        push_json_number(out, b.distance);
        out.push_str(",\"direction\":");
        push_json_string(out, b.direction);
        out.push('}');
    }
}

struct Basis {
    forward: [f64; 3],
    right: [f64; 3],
    up: [f64; 3],
}

impl Basis {
    fn new(forward: [f64; 3], yaw: f32, _pitch: f32) -> Self {
        let forward = normalize(forward).unwrap_or([0.0, 0.0, 1.0]);
        let world_up = [0.0, 1.0, 0.0];
        let mut right = cross(forward, world_up);
        if len(right) < 1e-4 {
            // Looking straight up/down: derive right from yaw.
            // Minecraft yaw: 0 = +Z, 90 = -X.
            let yr = yaw.to_radians() as f64;
            right = [-yr.cos(), 0.0, -yr.sin()];
            if len(right) < 1e-4 {
                right = [1.0, 0.0, 0.0];
            }
        }
        let right = normalize(right).unwrap_or([1.0, 0.0, 0.0]);
        let up = normalize(cross(right, forward)).unwrap_or([0.0, 1.0, 0.0]);
        Self { forward, right, up }
    }

    /// Returns (distance, p_forward, horizontal_angle_deg, vertical_angle_deg).
    fn project(&self, eye: [f64; 3], point: [f64; 3]) -> Option<(f64, f64, f64, f64)> {
        let rel = sub(point, eye);
        let dist = len(rel);
        if dist < 1e-5 {
            return None;
        }
        let fwd = dot(rel, self.forward);
        let h = dot(rel, self.right);
        let v = dot(rel, self.up);
        let h_deg = h.atan2(fwd).to_degrees();
        let v_deg = v.atan2(fwd).to_degrees();
        Some((dist, fwd, h_deg, v_deg))
    }
}

pub fn capture(host: &dyn Host, viewer: PlayerRef, viewer_uuid: u128, cfg: &Config) -> FrustumSnapshot {
    let entity = viewer.entity();
    let Some(eye) = entity.eye_position(host) else {
        return FrustumSnapshot::unavailable(cfg, "无法读取玩家眼睛位置");
    };
    let Some(view_vec) = entity.view_vector(host) else {
        return FrustumSnapshot::unavailable(cfg, "无法读取玩家视线方向");
    };
    let rotation = entity.rotation(host).unwrap_or([0.0, 0.0]);
    let yaw = rotation[0];
    let pitch = rotation[1];
    let Some(level) = viewer.level(host) else {
        return FrustumSnapshot::unavailable(cfg, "无法读取玩家所在维度");
    };
    let dimension = viewer
        .dimension(host)
        .and_then(identifier_id)
        .unwrap_or_else(|| "minecraft:overworld".to_string());

    let basis = Basis::new(view_vec, yaw, pitch);
    let max_dist = cfg.snapshot_max_distance;

    let viewer_is_spectator = viewer.is_spectator(host).unwrap_or(false);
    let (entities, entities_truncated) =
        collect_entities(host, level, viewer_uuid, viewer_is_spectator, eye, &basis, cfg);
    let (blocks, transparent_blocks, blocks_truncated) =
        collect_blocks(host, level, eye, &basis, cfg);

    let truncated = entities_truncated || blocks_truncated;
    let summary = build_summary(
        &dimension,
        yaw,
        pitch,
        &entities,
        &blocks,
        &transparent_blocks,
        truncated,
    );

    FrustumSnapshot {
        available: true,
        dimension,
        eye,
        yaw,
        pitch,
        horizontal_fov: cfg.horizontal_fov,
        vertical_fov: cfg.vertical_fov,
        max_distance: max_dist,
        entities,
        blocks,
        transparent_blocks,
        truncated,
        summary,
    }
}

fn identifier_id(id: Identifier) -> Option<String> {
    let s = id.to_string();
    (!s.is_empty()).then_some(s)
}

fn collect_entities(
    host: &dyn Host,
    level: LevelRef,
    viewer_uuid: u128,
    viewer_is_spectator: bool,
    eye: [f64; 3],
    basis: &Basis,
    cfg: &Config,
) -> (Vec<EntityRec>, bool) {
    let max_dist = cfg.snapshot_max_distance;
    let range_min = [
        (eye[0] - max_dist).clamp(-29_999_900.0, 29_999_900.0),
        (eye[1] - max_dist).clamp(-2048.0, 2048.0),
        (eye[2] - max_dist).clamp(-29_999_900.0, 29_999_900.0),
    ];
    let range_max = [
        (eye[0] + max_dist).clamp(-29_999_900.0, 29_999_900.0),
        (eye[1] + max_dist).clamp(-2048.0, 2048.0),
        (eye[2] + max_dist).clamp(-29_999_900.0, 29_999_900.0),
    ];
    let Some(raw_entities) = level.entities_in(host, range_min, range_max) else {
        return (Vec::new(), false);
    };

    let half_h = cfg.horizontal_fov.to_radians() * 0.5;
    let half_v = cfg.vertical_fov.to_radians() * 0.5;
    let margin = ENTITY_FOV_MARGIN_DEG.to_radians();
    let max_h_tan = (half_h + margin).tan().max(0.01);
    let max_v_tan = (half_v + margin).tan().max(0.01);

    let mut visible: Vec<EntityRec> = Vec::new();
    for ent in raw_entities {
        if ent.known_uuid(host) == Some(viewer_uuid) {
            continue;
        }
        if ent.is_invisible(host) == Some(true) {
            continue;
        }
        let type_id = ent
            .kind(host)
            .map(|k| k.id(host))
            .unwrap_or_else(|| "minecraft:unknown".to_string());
        if is_ignored_entity(&type_id) {
            continue;
        }
        if type_id == "minecraft:player" {
            if !cfg.include_other_players {
                continue;
            }
            if !viewer_is_spectator {
                if let Some(uuid) = ent.known_uuid(host) {
                    if let Some(p) = host.player(uuid) {
                        if p.is_spectator(host) == Some(true) {
                            continue;
                        }
                    }
                }
            }
        }

        let center = ent.position(host).unwrap_or([0.0; 3]);
        let center_rel = sub(center, eye);
        if len(center_rel) > max_dist + 2.0 {
            continue;
        }

        let bbox = ent.bounding_box(host);
        let samples = entity_samples(center, bbox, basis);
        let mut chosen: Option<(f64, f64, f64, f64)> = None;
        for (idx, point) in samples.iter().enumerate() {
            let Some((dist, fwd, h_deg, v_deg)) = basis.project(eye, *point) else {
                continue;
            };
            if dist > max_dist + 0.75 {
                continue;
            }
            if fwd <= 0.0 {
                continue;
            }
            let h = h_deg.to_radians();
            let v = v_deg.to_radians();
            if h.abs() > half_h + margin || v.abs() > half_v + margin {
                continue;
            }
            // Keep tan check as a redundant guard for very wide configs.
            if (h.tan().abs() > max_h_tan && h.abs() + 1e-4 > half_h + margin)
                || (v.tan().abs() > max_v_tan && v.abs() + 1e-4 > half_v + margin)
            {
                continue;
            }
            if is_occluded(host, level, eye, *point, dist) {
                continue;
            }
            // Prefer the center sample (index 0); otherwise the closest visible sample.
            if idx == 0 {
                chosen = Some((dist, fwd, h_deg, v_deg));
                break;
            }
            if chosen.is_none() || dist < chosen.unwrap().0 {
                chosen = Some((dist, fwd, h_deg, v_deg));
            }
        }
        let Some((dist, _fwd, h_deg, v_deg)) = chosen else {
            continue;
        };
        let name = ent
            .name(host)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| type_id.clone());
        visible.push(EntityRec {
            type_id,
            name,
            distance: dist,
            direction: direction_label(h_deg),
            angle_h: h_deg,
            angle_v: v_deg,
            pos: center,
        });
    }

    visible.sort_by(|a, b| a.distance.total_cmp(&b.distance));
    let truncated = visible.len() > cfg.max_entities;
    visible.truncate(cfg.max_entities);
    (visible, truncated)
}

fn entity_samples(center: [f64; 3], bbox: Option<[[f64; 3]; 2]>, basis: &Basis) -> Vec<[f64; 3]> {
    let Some([min, max]) = bbox else {
        return vec![center];
    };
    let mid = [(min[0] + max[0]) * 0.5, (min[1] + max[1]) * 0.5, (min[2] + max[2]) * 0.5];
    let top_mid = [mid[0], max[1], mid[2]];
    let bottom_mid = [mid[0], min[1] + 0.05, mid[2]];
    let mut out = Vec::with_capacity(ENTITY_SAMPLE_COUNT);
    out.push(mid);
    out.push(top_mid);
    out.push(bottom_mid);
    for x in [min[0], max[0]] {
        for y in [min[1] + 0.05, max[1]] {
            for z in [min[2], max[2]] {
                out.push([x, y, z]);
            }
        }
    }
    // Horizontal edge midpoints relative to the viewer, useful for wide entities.
    let half_w = ((max[0] - min[0]).powi(2) + (max[2] - min[2]).powi(2)).sqrt() * 0.5;
    if half_w > 0.1 {
        out.push(add_scaled(mid, basis.right, half_w));
        out.push(add_scaled(mid, basis.right, -half_w));
    }
    out
}

fn is_occluded(host: &dyn Host, level: LevelRef, eye: [f64; 3], target: [f64; 3], target_dist: f64) -> bool {
    let Some(dir) = normalize(sub(target, eye)) else {
        return false;
    };
    let mut dummy = Vec::new();
    let (hit, _) = trace_ray(host, level, eye, dir, target_dist, false, &mut dummy);
    match hit {
        Some(h) => h.distance < target_dist - OCCLUSION_EPS,
        None => false,
    }
}

fn collect_blocks(
    host: &dyn Host,
    level: LevelRef,
    eye: [f64; 3],
    basis: &Basis,
    cfg: &Config,
) -> (Vec<BlockRec>, Vec<BlockRec>, bool) {
    let max_dist = cfg.snapshot_max_distance;
    let cols = cfg.ray_columns.max(1);
    let rows = cfg.ray_rows.max(1);
    let tan_h = (cfg.horizontal_fov.to_radians() * 0.5).tan();
    let tan_v = (cfg.vertical_fov.to_radians() * 0.5).tan();

    // position -> (id, distance)
    let mut opaque_map: BTreeMap<[i32; 3], (String, f64)> = BTreeMap::new();
    let mut trans_map: BTreeMap<[i32; 3], (String, f64)> = BTreeMap::new();
    let mut trans_scratch = Vec::new();

    for row in 0..rows {
        let ny = (1.0 - 2.0 * (row as f64 + 0.5) / rows as f64) * tan_v;
        for col in 0..cols {
            let nx = (2.0 * (col as f64 + 0.5) / cols as f64 - 1.0) * tan_h;
            let mut dir = add_scaled(basis.forward, basis.right, nx);
            dir = add_scaled(dir, basis.up, ny);
            let Some(dir) = normalize(dir) else {
                continue;
            };
            trans_scratch.clear();
            let (hit, _) = trace_ray(
                host,
                level,
                eye,
                dir,
                max_dist,
                cfg.include_transparent_blocks && cfg.max_transparent_blocks > 0,
                &mut trans_scratch,
            );
            if let Some(h) = hit {
                opaque_map
                    .entry(h.pos)
                    .and_modify(|e| {
                        if h.distance < e.1 {
                            *e = (h.id.clone(), h.distance);
                        }
                    })
                    .or_insert((h.id, h.distance));
            }
            if cfg.include_transparent_blocks && cfg.max_transparent_blocks > 0 {
                for t in trans_scratch.drain(..) {
                    trans_map
                        .entry(t.pos)
                        .and_modify(|e| {
                            if t.distance < e.1 {
                                *e = (t.id.clone(), t.distance);
                            }
                        })
                        .or_insert((t.id, t.distance));
                }
            }
        }
    }

    let make_rec = |pos: [i32; 3], (id, distance): (String, f64)| -> BlockRec {
        let center = [pos[0] as f64 + 0.5, pos[1] as f64 + 0.5, pos[2] as f64 + 0.5];
        let (h_deg, _) = basis
            .project(eye, center)
            .map(|(_, _, h, v)| (h, v))
            .unwrap_or((0.0, 0.0));
        BlockRec { id, pos, distance, direction: direction_label(h_deg) }
    };

    let mut blocks: Vec<BlockRec> = opaque_map.into_iter().map(|(p, v)| make_rec(p, v)).collect();
    blocks.sort_by(|a, b| a.distance.total_cmp(&b.distance));

    let mut transparent_blocks: Vec<BlockRec> =
        trans_map.into_iter().map(|(p, v)| make_rec(p, v)).collect();
    transparent_blocks.sort_by(|a, b| a.distance.total_cmp(&b.distance));

    let mut truncated = false;
    if blocks.len() > cfg.max_blocks {
        blocks.truncate(cfg.max_blocks);
        truncated = true;
    }
    if transparent_blocks.len() > cfg.max_transparent_blocks {
        transparent_blocks.truncate(cfg.max_transparent_blocks);
        truncated = true;
    }
    (blocks, transparent_blocks, truncated)
}

struct RayHit {
    pos: [i32; 3],
    id: String,
    distance: f64,
}

fn trace_ray(
    host: &dyn Host,
    level: LevelRef,
    origin: [f64; 3],
    dir: [f64; 3],
    max_dist: f64,
    collect_transparent: bool,
    transparent_out: &mut Vec<RayHit>,
) -> (Option<RayHit>, ()) {
    let mut voxel = [
        origin[0].floor() as i32,
        origin[1].floor() as i32,
        origin[2].floor() as i32,
    ];
    let mut step = [0i32; 3];
    let mut t_delta = [f64::INFINITY; 3];
    let mut t_max = [f64::INFINITY; 3];
    for i in 0..3 {
        if dir[i] > RAY_EPS {
            step[i] = 1;
            t_delta[i] = 1.0 / dir[i];
            t_max[i] = ((voxel[i] + 1) as f64 - origin[i]) / dir[i];
        } else if dir[i] < -RAY_EPS {
            step[i] = -1;
            t_delta[i] = 1.0 / (-dir[i]);
            t_max[i] = (voxel[i] as f64 - origin[i]) / dir[i];
        }
    }

    let mut t = 0.0;
    let max_steps = (max_dist * 3.0).ceil() as usize + 8;
    for _ in 0..max_steps {
        let Some(state) = level.block_state(host, voxel) else {
            return (None, ());
        };
        let states = host.block_states();
        let is_air = states.is_air(state).unwrap_or(false);
        if !is_air {
            let solid_render = states.is_solid_render(state).unwrap_or(false);
            if solid_render {
                let id = host
                    .block_state_string(state)
                    .map(|s| block_id_from_state(&s))
                    .unwrap_or_else(|| "minecraft:unknown".to_string());
                if t <= max_dist + 1e-4 {
                    return (
                        Some(RayHit { pos: voxel, id, distance: t.max(0.0) }),
                        (),
                    );
                }
                return (None, ());
            } else if collect_transparent {
                if let Some(s) = host.block_state_string(state) {
                    let id = block_id_from_state(&s);
                    if !is_ignored_transparent(&id) {
                        transparent_out.push(RayHit {
                            pos: voxel,
                            id,
                            distance: t.max(0.0),
                        });
                    }
                }
            }
        }

        let axis = if t_max[0] <= t_max[1] && t_max[0] <= t_max[2] {
            0
        } else if t_max[1] <= t_max[2] {
            1
        } else {
            2
        };
        t = t_max[axis];
        if t > max_dist {
            break;
        }
        voxel[axis] += step[axis];
        t_max[axis] += t_delta[axis];
    }
    (None, ())
}

fn block_id_from_state(s: &str) -> String {
    let id = s.split('[').next().unwrap_or(s).trim();
    if id.is_empty() {
        "minecraft:unknown".to_string()
    } else {
        id.to_string()
    }
}

fn is_ignored_entity(type_id: &str) -> bool {
    matches!(
        type_id,
        "minecraft:marker"
            | "minecraft:interaction"
            | "minecraft:area_effect_cloud"
            | "minecraft:lightning_bolt"
            | "minecraft:fishing_bobber"
            | "minecraft:eye_of_ender"
    )
}

fn is_ignored_transparent(id: &str) -> bool {
    let name = id.strip_prefix("minecraft:").unwrap_or(id);
    matches!(
        name,
        "water"
            | "lava"
            | "bubble_column"
            | "air"
            | "cave_air"
            | "void_air"
            | "light"
            | "structure_void"
            | "short_grass"
            | "tall_grass"
            | "fern"
            | "large_fern"
            | "dead_bush"
            | "vine"
            | "seagrass"
            | "tall_seagrass"
            | "kelp"
            | "kelp_plant"
            | "sugar_cane"
            | "sweet_berry_bush"
            | "moss_carpet"
            | "snow"
            | "wall_torch"
            | "torch"
            | "redstone_wire"
            | "tripwire"
    )
}

fn direction_label(h_deg: f64) -> &'static str {
    let a = h_deg.abs();
    if a <= 12.0 {
        "正前"
    } else if a <= 55.0 {
        if h_deg < 0.0 {
            "左前"
        } else {
            "右前"
        }
    } else if a <= 125.0 {
        if h_deg < 0.0 {
            "左侧"
        } else {
            "右侧"
        }
    } else if h_deg < 0.0 {
        "左后"
    } else {
        "右后"
    }
}

fn build_summary(
    dimension: &str,
    yaw: f32,
    pitch: f32,
    entities: &[EntityRec],
    blocks: &[BlockRec],
    transparent: &[BlockRec],
    truncated: bool,
) -> String {
    let mut s = String::new();
    let _ = write!(
        s,
        "第一人称视锥快照（{}，yaw {:.0}°，pitch {:.0}°）：可见实体 {} 个，实心方块 {} 处",
        dimension,
        yaw,
        pitch,
        entities.len(),
        blocks.len()
    );
    if !transparent.is_empty() {
        let _ = write!(s, "，透光/非整方块 {} 处", transparent.len());
    }
    if let Some(e) = entities.first() {
        let _ = write!(s, "；最近实体 {} {} {:.1} 格（{}）", e.name, e.type_id, e.distance, e.direction);
    }
    if let Some(b) = blocks.first() {
        let _ = write!(s, "；最近实心方块 {} [{},{},{}] {:.1} 格", b.id, b.pos[0], b.pos[1], b.pos[2], b.distance);
    }
    if truncated {
        s.push_str("；结果已按上限截断");
    }
    s
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add_scaled(a: [f64; 3], b: [f64; 3], scale: f64) -> [f64; 3] {
    [a[0] + b[0] * scale, a[1] + b[1] * scale, a[2] + b[2] * scale]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn len(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

fn normalize(a: [f64; 3]) -> Option<[f64; 3]> {
    let l = len(a);
    if l < 1e-9 || !l.is_finite() {
        None
    } else {
        Some([a[0] / l, a[1] / l, a[2] / l])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fov_projection_works() {
        let b = Basis::new([0.0, 0.0, 1.0], 0.0, 0.0);
        let (dist, fwd, h, v) = b.project([0.0; 3], [0.0, 0.0, 5.0]).unwrap();
        assert!((dist - 5.0).abs() < 1e-6);
        assert!((fwd - 5.0).abs() < 1e-6);
        assert!(h.abs() < 1e-6 && v.abs() < 1e-6);
        let (_, _, h, _) = b.project([0.0; 3], [1.0, 0.0, 1.0]).unwrap();
        assert!(h > 40.0 && h < 50.0); // to the right
    }

    #[test]
    fn vertical_look_uses_yaw_right() {
        let b = Basis::new([0.0, 1.0, 0.0], 0.0, -90.0);
        assert!((b.right[0] + 1.0).abs() < 1e-6);
        assert_eq!(direction_label(0.0), "正前");
        assert_eq!(direction_label(-30.0), "左前");
        assert_eq!(direction_label(30.0), "右前");
    }

    #[test]
    fn strips_block_state_properties() {
        assert_eq!(
            block_id_from_state("minecraft:oak_log[axis=y]"),
            "minecraft:oak_log"
        );
        assert_eq!(block_id_from_state("minecraft:stone"), "minecraft:stone");
        assert!(is_ignored_transparent("minecraft:water"));
        assert!(!is_ignored_transparent("minecraft:glass"));
    }
}
