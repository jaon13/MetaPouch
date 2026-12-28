//! Interactive liquid-jelly Metapy mascot renderer (`glow` GLSL 330 SDF shader + `egui::Painter` fallback)
//! paired with spring-damper squash/stretch physics, droplets, natural blinking, and expressive face overlay.

use std::sync::{Arc, Mutex};

use eframe::egui_glow;
use eframe::glow::{self, HasContext as _};
use egui::{
    Align2, Color32, CornerRadius, FontId, Mesh, PaintCallback, Painter, Pos2, Rect, Sense, Shape,
    Stroke, Ui, Vec2,
    epaint::{EllipseShape, Vertex, WHITE_UV},
};

use crate::settings::JellyMood;
use crate::theme::{lerp_color, mood_accent};

/// High-level semantic animation state driving Metapy's motion, rings, and facial expression.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MetapyVisualState {
    #[default]
    Idle,
    Hover,
    Locked,
    Compressing,
    Extracting,
    Verifying,
    Done,
}

impl MetapyVisualState {
    const fn is_busy(self) -> bool {
        matches!(self, Self::Compressing | Self::Extracting | Self::Verifying)
    }
}

/// Tiny translucent jelly droplet spawned on pokes, completions, or energetic transitions.
#[derive(Debug, Clone, Copy)]
pub struct MetapyDroplet {
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    pub radius: f32,
    pub life: f32,
    pub max_life: f32,
    pub color: [f32; 3],
}

/// Spring-damper physical state for Metapy's jelly body, cursor tracking, blinking, and droplets.
#[derive(Debug, Clone)]
pub struct MetapyPhysics {
    sx: f32,
    sy: f32,
    vx: f32,
    vy: f32,
    ox: f32,
    vox: f32,
    oy: f32,
    voy: f32,
    eye_x: f32,
    eye_y: f32,
    blink: f32,
    blink_timer: f32,
    next_blink: f32,
    energy: f32,
    wrong_tint: f32,
    happy_until_s: f32,
    speaking: bool,
    time_s: f32,
    cur_c1: [f32; 3],
    cur_c2: [f32; 3],
    cur_c3: [f32; 3],
    cur_c4: [f32; 3],
    droplets: Vec<MetapyDroplet>,
    rng_state: u32,
}

impl MetapyPhysics {
    /// Initialize Metapy physics anchored to the given mood colors.
    #[must_use]
    pub fn new(mood: JellyMood) -> Self {
        let (c1, c2, c3, c4) = mood.shader_colors();
        Self {
            sx: 1.0,
            sy: 1.0,
            vx: 0.0,
            vy: 0.0,
            ox: 0.0,
            vox: 0.0,
            oy: 0.0,
            voy: 0.0,
            eye_x: 0.0,
            eye_y: 0.0,
            blink: 0.0,
            blink_timer: 0.0,
            next_blink: 2.6,
            energy: 0.08,
            wrong_tint: 0.0,
            happy_until_s: 0.0,
            speaking: false,
            time_s: 0.0,
            cur_c1: c1,
            cur_c2: c2,
            cur_c3: c3,
            cur_c4: c4,
            droplets: Vec::new(),
            rng_state: 0x9E37_79B9,
        }
    }

    /// Apply a soft playful squash impulse when the user clicks or taps Metapy.
    pub fn poke(&mut self) {
        self.vx = (self.vx + 2.8).clamp(-6.0, 6.0);
        self.vy = (self.vy - 3.2).clamp(-6.0, 6.0);
        self.voy = (self.voy + 0.55).clamp(-3.0, 3.0);
        self.happy_until_s = self.happy_until_s.max(self.time_s + 0.45);
    }

    /// Gently wobble and show happy eyes while the user pets (drags across) Metapy.
    pub fn pet(&mut self, dx: f32, dy: f32, mood: JellyMood) {
        let nx = dx.clamp(-24.0, 24.0) * 0.065;
        let ny = dy.clamp(-24.0, 24.0) * 0.045;
        self.vox = (self.vox + nx).clamp(-4.2, 4.2);
        self.voy = (self.voy - ny).clamp(-2.2, 2.2);
        self.vx = (self.vx + nx.abs() * 0.45).clamp(-5.0, 5.0);
        self.vy = (self.vy - nx.abs() * 0.35).clamp(-5.0, 5.0);
        self.happy_until_s = self.happy_until_s.max(self.time_s + 1.2);
        if self.droplets.len() < 12 && (dx.abs() + dy.abs()) > 3.5 {
            self.spawn_droplets(1, true, mood);
        }
    }

    /// Energetic celebratory jump and droplet burst (e.g., on double-click mood switch).
    pub fn celebrate_jump(&mut self, mood: JellyMood) {
        self.voy = (self.voy + 2.35).clamp(-3.0, 3.8);
        self.vy = (self.vy + 3.4).clamp(-6.0, 6.0);
        self.vx = (self.vx - 2.6).clamp(-6.0, 6.0);
        self.happy_until_s = self.happy_until_s.max(self.time_s + 1.8);
        self.spawn_droplets(10, true, mood);
    }

    /// Trigger a horizontal head-shake recoil and brief rosy tint for a wrong password.
    pub fn trigger_wrong_password(&mut self) {
        self.vox = 5.4;
        self.ox = -0.06;
        self.vx += 2.1;
        self.vy -= 1.8;
        self.wrong_tint = 1.0;
        self.happy_until_s = 0.0;
    }

    /// Trigger a cheerful completion hop, happy `^ ^` eyes, and celebratory droplet burst.
    pub fn trigger_done_hop(&mut self, mood: JellyMood) {
        self.voy = 1.85;
        self.vy = 2.8;
        self.vx = -2.2;
        self.happy_until_s = self.time_s + 2.2;
        self.spawn_droplets(12, true, mood);
    }

    /// Spawn translucent jelly droplets around Metapy (`outward = true` bursts away, `false` drifts inward).
    pub fn spawn_droplets(&mut self, count: usize, outward: bool, mood: JellyMood) {
        let (c1, c2, c3, c4) = mood.shader_colors();
        let palette = [c1, c2, c3, c4];
        for i in 0..count {
            let angle = self.next_f32() * std::f32::consts::TAU;
            let dist = if outward {
                0.34 + self.next_f32() * 0.14
            } else {
                0.68 + self.next_f32() * 0.22
            };
            let speed = if outward {
                0.75 + self.next_f32() * 1.15
            } else {
                -(0.35 + self.next_f32() * 0.45)
            };
            let max_life = 0.55 + self.next_f32() * 0.65;
            let radius = 0.032 + self.next_f32() * 0.038;
            let col = palette[i % palette.len()];
            self.droplets.push(MetapyDroplet {
                x: angle.cos() * dist,
                y: angle.sin() * dist + 0.04,
                vx: angle.cos() * speed,
                vy: angle.sin() * speed + if outward { 0.42 } else { 0.0 },
                radius,
                life: max_life,
                max_life,
                color: col,
            });
        }
        if self.droplets.len() > 48 {
            let excess = self.droplets.len() - 48;
            self.droplets.drain(0..excess);
        }
    }

    /// Advance spring-damper physics, color blending, blinking, and droplets by `dt` seconds.
    pub fn step(
        &mut self,
        dt: f32,
        state: MetapyVisualState,
        mood: JellyMood,
        pointer_norm: (f32, f32),
    ) {
        let dt = dt.clamp(0.0, 0.05);
        self.time_s += dt;

        let target_energy = match state {
            MetapyVisualState::Idle => 0.10,
            MetapyVisualState::Hover => 0.28,
            MetapyVisualState::Locked => 0.18,
            MetapyVisualState::Compressing | MetapyVisualState::Extracting => 0.92,
            MetapyVisualState::Verifying => 0.72,
            MetapyVisualState::Done => 0.42,
        };
        let energy_rate = (dt * 4.5).min(1.0);
        self.energy += (target_energy - self.energy) * energy_rate;

        // Smooth mood color transition
        let (tc1, tc2, tc3, tc4) = mood.shader_colors();
        let col_rate = (dt * 5.2).min(1.0);
        self.cur_c1 = lerp_rgb(self.cur_c1, tc1, col_rate);
        self.cur_c2 = lerp_rgb(self.cur_c2, tc2, col_rate);
        self.cur_c3 = lerp_rgb(self.cur_c3, tc3, col_rate);
        self.cur_c4 = lerp_rgb(self.cur_c4, tc4, col_rate);

        // Breathing target + gentle busy bounce
        let breath_freq = if state.is_busy() { 5.4 } else { 2.2 };
        let breath_amp = if state.is_busy() {
            0.055
        } else if state == MetapyVisualState::Hover {
            0.036
        } else {
            0.024
        };
        let breath = (self.time_s * breath_freq).sin() * breath_amp;
        let target_sx = 1.0 + breath;
        let target_sy = 1.0 - breath * 1.12;

        // Squash/stretch spring-damper
        let k_body = 140.0_f32;
        let d_body = 11.5_f32;
        let ax = (target_sx - self.sx) * k_body - self.vx * d_body;
        let ay = (target_sy - self.sy) * k_body - self.vy * d_body;
        self.vx += ax * dt;
        self.vy += ay * dt;
        self.sx = (self.sx + self.vx * dt).clamp(0.74, 1.32);
        self.sy = (self.sy + self.vy * dt).clamp(0.72, 1.34);

        // Horizontal head-shake spring-damper
        let k_shake = 230.0_f32;
        let d_shake = 10.5_f32;
        let aox = -self.ox * k_shake - self.vox * d_shake;
        self.vox += aox * dt;
        self.ox = (self.ox + self.vox * dt).clamp(-0.32, 0.32);

        // Vertical float / jump spring-damper
        let float_target = if state.is_busy() {
            (self.time_s * 4.2).sin().abs() * 0.06
        } else {
            (self.time_s * 1.8).sin() * 0.026
        };
        let k_y = 95.0_f32;
        let d_y = 9.2_f32;
        let aoy = (float_target - self.oy) * k_y - self.voy * d_y;
        self.voy += aoy * dt;
        self.oy = (self.oy + self.voy * dt).clamp(-0.18, 0.42);

        // Smooth cursor look tracking
        let px = pointer_norm.0.clamp(-1.0, 1.0);
        let py = pointer_norm.1.clamp(-1.0, 1.0);
        let look_rate = (dt * 9.0).min(1.0);
        self.eye_x += (px - self.eye_x) * look_rate;
        self.eye_y += (py - self.eye_y) * look_rate;

        // Wrong-password tint decay
        self.wrong_tint = (self.wrong_tint - dt * 1.15).max(0.0);

        // Natural blinking cycle
        self.step_blink(dt);

        // Droplet kinematics
        self.step_droplets(dt);

        // Ambient bubble emission while busy
        if state.is_busy() && self.droplets.len() < 10 && self.next_f32() < dt * 5.0 {
            self.spawn_droplets(1, true, mood);
        }
    }

    fn step_blink(&mut self, dt: f32) {
        if self.blink_timer > 0.0 {
            self.blink_timer = (self.blink_timer - dt).max(0.0);
            let p = 1.0 - self.blink_timer / 0.16;
            self.blink = (p * std::f32::consts::PI).sin().clamp(0.0, 1.0);
        } else {
            self.blink = 0.0;
            self.next_blink -= dt;
            if self.next_blink <= 0.0 {
                self.blink_timer = 0.16;
                self.next_blink = 2.6 + self.next_f32() * 2.8;
            }
        }
    }

    fn step_droplets(&mut self, dt: f32) {
        for d in &mut self.droplets {
            d.life -= dt;
            d.vy -= 1.35 * dt;
            d.x += d.vx * dt;
            d.y += d.vy * dt;
        }
        self.droplets.retain(|d| d.life > 0.0);
    }

    /// Set whether Metapy is actively speaking (drives animated talking mouth & wave energy).
    pub fn set_speaking(&mut self, speaking: bool) {
        self.speaking = speaking;
    }

    /// Returns `true` while Metapy is actively speaking.
    #[cfg(test)]
    #[must_use]
    pub fn is_speaking(&self) -> bool {
        self.speaking
    }

    /// Returns `true` while any lively continuous animation or transient impulse is active.
    #[must_use]
    pub fn is_animating(&self, state: MetapyVisualState) -> bool {
        let moving_spring = self.vx.abs() > 0.004
            || self.vy.abs() > 0.004
            || self.ox.abs() > 0.002
            || self.vox.abs() > 0.004
            || self.voy.abs() > 0.004;
        state.is_busy()
            || matches!(
                state,
                MetapyVisualState::Hover | MetapyVisualState::Locked | MetapyVisualState::Done
            )
            || self.wrong_tint > 0.005
            || self.time_s < self.happy_until_s
            || self.speaking
            || !self.droplets.is_empty()
            || moving_spring
            || self.blink > 0.01
    }

    #[cfg(test)]
    #[must_use]
    pub fn ox(&self) -> f32 {
        self.ox
    }

    #[cfg(test)]
    #[must_use]
    pub fn sx(&self) -> f32 {
        self.sx
    }

    #[cfg(test)]
    #[must_use]
    pub fn sy(&self) -> f32 {
        self.sy
    }

    #[must_use]
    pub fn wrong_tint(&self) -> f32 {
        self.wrong_tint
    }

    #[must_use]
    pub fn time_s(&self) -> f32 {
        self.time_s
    }

    #[must_use]
    pub fn is_happy(&self) -> bool {
        self.time_s < self.happy_until_s
    }

    #[cfg(test)]
    #[must_use]
    pub fn droplet_count(&self) -> usize {
        self.droplets.len()
    }

    #[must_use]
    pub fn colors(&self) -> ([f32; 3], [f32; 3], [f32; 3], [f32; 3]) {
        (self.cur_c1, self.cur_c2, self.cur_c3, self.cur_c4)
    }

    /// Build GPU shader uniform snapshot for the current frame.
    #[must_use]
    pub fn uniforms(
        &self,
        size_px: [f32; 2],
        state: MetapyVisualState,
        dark_mode: bool,
        colorkey: bool,
    ) -> MetapyUniforms {
        MetapyUniforms {
            size_px,
            time_s: self.time_s,
            squash: [self.sx, self.sy],
            offset: [self.ox, self.oy],
            energy: self.energy,
            wrong_tint: self.wrong_tint,
            locked: if state == MetapyVisualState::Locked {
                1.0
            } else {
                0.0
            },
            dark_mode: if dark_mode { 1.0 } else { 0.0 },
            colorkey: if colorkey { 1.0 } else { 0.0 },
            c1: self.cur_c1,
            c2: self.cur_c2,
            c3: self.cur_c3,
            c4: self.cur_c4,
        }
    }

    fn next_f32(&mut self) -> f32 {
        let mut x = self.rng_state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng_state = x;
        (x & 0x00FF_FFFF) as f32 / 16_777_216.0
    }
}

/// Plain-data uniform snapshot passed into [`MetapyGlRenderer::paint`].
#[derive(Debug, Clone, Copy)]
pub struct MetapyUniforms {
    pub size_px: [f32; 2],
    pub time_s: f32,
    pub squash: [f32; 2],
    pub offset: [f32; 2],
    pub energy: f32,
    pub wrong_tint: f32,
    pub locked: f32,
    pub dark_mode: f32,
    pub colorkey: f32,
    pub c1: [f32; 3],
    pub c2: [f32; 3],
    pub c3: [f32; 3],
    pub c4: [f32; 3],
}

struct UniformLocations {
    u_size: Option<glow::UniformLocation>,
    u_time: Option<glow::UniformLocation>,
    u_squash: Option<glow::UniformLocation>,
    u_offset: Option<glow::UniformLocation>,
    u_energy: Option<glow::UniformLocation>,
    u_wrong_tint: Option<glow::UniformLocation>,
    u_locked: Option<glow::UniformLocation>,
    u_dark_mode: Option<glow::UniformLocation>,
    u_colorkey: Option<glow::UniformLocation>,
    u_c1: Option<glow::UniformLocation>,
    u_c2: Option<glow::UniformLocation>,
    u_c3: Option<glow::UniformLocation>,
    u_c4: Option<glow::UniformLocation>,
}

const VERT_SRC: &str = r#"#version 330 core
out vec2 v_uv;
void main() {
    vec2 pos = vec2((gl_VertexID == 1) ? 3.0 : -1.0,
                    (gl_VertexID == 2) ? 3.0 : -1.0);
    v_uv = 0.5 * pos + 0.5;
    gl_Position = vec4(pos, 0.0, 1.0);
}
"#;

const FRAG_SRC: &str = r#"#version 330 core
in vec2 v_uv;
out vec4 fragColor;

uniform vec2 u_size;
uniform float u_time;
uniform vec2 u_squash;
uniform vec2 u_offset;
uniform float u_energy;
uniform float u_wrong_tint;
uniform float u_locked;
uniform float u_dark_mode;
uniform float u_colorkey;
uniform vec3 u_c1;
uniform vec3 u_c2;
uniform vec3 u_c3;
uniform vec3 u_c4;

float hash21(vec2 p) {
    return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453);
}

float vnoise(vec2 p) {
    vec2 i = floor(p);
    vec2 f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(
        mix(hash21(i), hash21(i + vec2(1.0, 0.0)), f.x),
        mix(hash21(i + vec2(0.0, 1.0)), hash21(i + vec2(1.0, 1.0)), f.x),
        f.y
    );
}

float fbm(vec2 p) {
    float v = 0.0;
    float a = 0.5;
    mat2 m = mat2(0.8, -0.6, 0.6, 0.8);
    for (int i = 0; i < 4; ++i) {
        v += a * vnoise(p);
        p = m * p * 2.02;
        a *= 0.5;
    }
    return v;
}

float metapySdf(vec2 p, float t) {
    float ang = atan(p.y, p.x);
    float wobble = sin(ang * 3.0 + t * 2.0) * (0.009 + u_energy * 0.032)
                 + sin(ang * 5.0 - t * 2.7) * (0.005 + u_energy * 0.018);
    vec2 bodyP = vec2(p.x / (1.08 + smoothstep(0.15, -0.55, p.y) * 0.14), (p.y + 0.06) * 1.16);
    float bodyD = length(bodyP) - (0.60 + wobble);
    float floorCut = -(p.y + 0.51);
    float kMax = 0.16;
    float hMax = clamp(0.5 - 0.5 * (bodyD - floorCut) / kMax, 0.0, 1.0);
    float baseD = mix(bodyD, floorCut, hMax) + kMax * hMax * (1.0 - hMax);
    vec2 tipP = vec2((p.x - sin(u_time * 2.2) * 0.032 - u_offset.x * 0.22) * 1.35, (p.y - 0.44) * 1.05);
    float tipD = length(tipP) - 0.19;
    float kMin = 0.22;
    float hMin = clamp(0.5 + 0.5 * (tipD - baseD) / kMin, 0.0, 1.0);
    return mix(tipD, baseD, hMin) - kMin * hMin * (1.0 - hMin);
}

void main() {
    float minDim = max(min(u_size.x, u_size.y), 1.0);
    vec2 ndc = v_uv * 2.0 - 1.0;
    vec2 p = ndc * (u_size / minDim) * 1.32;
    p.x -= u_offset.x;
    p.y -= u_offset.y;
    p /= max(u_squash, vec2(0.35));

    float t = u_time * (0.55 + u_energy * 0.95);
    float d = metapySdf(p, t);

    if (u_colorkey > 0.5 && d > 0.008) {
        discard;
    }

    float nz = sqrt(max(0.02, 1.0 - clamp(length(p) * 1.25, 0.0, 0.98)));

    vec2 uv = p * 1.45 + vec2(t * 0.14, -t * 0.10);
    vec2 q = vec2(fbm(uv), fbm(uv + vec2(4.1, 1.7) + t * 0.16));
    vec2 w = vec2(
        fbm(uv + 2.4 * q + vec2(1.5, 7.2) + t * 0.2),
        fbm(uv + 2.4 * q + vec2(6.4, 2.3) - t * 0.15)
    );
    float f = fbm(uv + 2.1 * w);

    vec3 col = mix(u_c1, u_c2, smoothstep(0.18, 0.65, f));
    col = mix(col, u_c3, smoothstep(0.42, 0.85, q.x));
    col = mix(col, u_c4, smoothstep(0.30, 0.80, w.y) * 0.72);
    col = mix(col, vec3(0.95, 0.35, 0.48), u_wrong_tint * 0.55);

    float innerGlow = smoothstep(0.0, -0.58, d);
    col = mix(col, mix(u_c3, vec3(1.0), 0.72), innerGlow * 0.40);
    float caustic = smoothstep(-0.08, -0.46, p.y) * smoothstep(0.0, -0.18, d) * 0.22;
    col += mix(u_c3, vec3(1.0), 0.72) * caustic;

    float fresnel = pow(1.0 - clamp(nz, 0.0, 1.0), 2.1);
    col += mix(u_c4, vec3(1.0), 0.78) * fresnel * (0.58 + u_energy * 0.24);

    if (u_locked > 0.01) {
        vec3 amber = vec3(1.0, 0.78, 0.32);
        col = mix(col, amber, fresnel * 0.48 * u_locked);
    }

    float isLight = 1.0 - u_dark_mode;
    vec2 specP = p - vec2(-0.25, 0.18);
    float specBlob = exp(-dot(specP * vec2(1.35, 2.2), specP * vec2(1.35, 2.2)) * 28.0);
    vec2 specDot = p - vec2(-0.12, 0.31);
    float specTiny = exp(-dot(specDot, specDot) * 260.0);
    col += vec3(1.0) * (specBlob * (isLight > 0.5 ? 0.58 : 0.48) + specTiny * 0.62);

    if (u_colorkey > 0.5) {
        col = clamp(max(col, vec3(0.04)), 0.0, 1.0);
        fragColor = vec4(col, 1.0);
    } else {
        float alpha = smoothstep(0.032, -0.014, d);
        float halo = exp(-max(0.0, d + 0.06) * 5.8) * (0.30 + u_energy * 0.22);
        vec3 haloCol = mix(
            mix(u_c1, u_c2, 0.5 + 0.5 * sin(t * 0.6)),
            vec3(0.95, 0.35, 0.48),
            u_wrong_tint * 0.6
        );
        vec3 outCol = mix(haloCol * halo, col, alpha);
        float outAlpha = clamp(alpha * 0.95 + halo * 0.46, 0.0, 1.0);
        fragColor = vec4(clamp(outCol, 0.0, 1.0) * outAlpha, outAlpha);
    }
}
"#;

/// Hardware-accelerated `glow` OpenGL 3.3 Core renderer for the Metapy teardrop SDF shader.
pub struct MetapyGlRenderer {
    program: glow::Program,
    vao: glow::VertexArray,
    locs: UniformLocations,
    destroyed: bool,
}

impl MetapyGlRenderer {
    /// Compile and link the Metapy shader program with an empty VAO.
    /// Logs to stderr and returns `None` cleanly if shader compilation or linking fails.
    #[must_use]
    pub fn new(gl: &glow::Context) -> Option<Self> {
        let vert = compile_shader(gl, glow::VERTEX_SHADER, VERT_SRC)?;
        let frag = match compile_shader(gl, glow::FRAGMENT_SHADER, FRAG_SRC) {
            Some(s) => s,
            None => {
                // SAFETY: `vert` is a valid shader handle created by `compile_shader` on `gl`.
                unsafe { gl.delete_shader(vert) };
                return None;
            }
        };

        // SAFETY: `gl` is a valid active OpenGL context; shader handles `vert` and `frag` are valid.
        let program = unsafe {
            let Ok(program) = gl.create_program() else {
                eprintln!("MetaPouch: failed to create Metapy GL program");
                gl.delete_shader(vert);
                gl.delete_shader(frag);
                return None;
            };
            gl.attach_shader(program, vert);
            gl.attach_shader(program, frag);
            gl.link_program(program);
            gl.detach_shader(program, vert);
            gl.detach_shader(program, frag);
            gl.delete_shader(vert);
            gl.delete_shader(frag);
            if !gl.get_program_link_status(program) {
                let log = gl.get_program_info_log(program);
                eprintln!("MetaPouch: Metapy shader link failed: {log}");
                gl.delete_program(program);
                return None;
            }
            program
        };

        // SAFETY: `gl` is a valid active OpenGL 3.3 context; empty VAO enables `gl_VertexID` draws.
        let vao = unsafe {
            match gl.create_vertex_array() {
                Ok(vao) => vao,
                Err(err) => {
                    eprintln!("MetaPouch: failed to create Metapy VAO: {err}");
                    gl.delete_program(program);
                    return None;
                }
            }
        };

        // SAFETY: `program` is linked and valid on `gl`.
        let locs = unsafe {
            UniformLocations {
                u_size: gl.get_uniform_location(program, "u_size"),
                u_time: gl.get_uniform_location(program, "u_time"),
                u_squash: gl.get_uniform_location(program, "u_squash"),
                u_offset: gl.get_uniform_location(program, "u_offset"),
                u_energy: gl.get_uniform_location(program, "u_energy"),
                u_wrong_tint: gl.get_uniform_location(program, "u_wrong_tint"),
                u_locked: gl.get_uniform_location(program, "u_locked"),
                u_dark_mode: gl.get_uniform_location(program, "u_dark_mode"),
                u_colorkey: gl.get_uniform_location(program, "u_colorkey"),
                u_c1: gl.get_uniform_location(program, "u_c1"),
                u_c2: gl.get_uniform_location(program, "u_c2"),
                u_c3: gl.get_uniform_location(program, "u_c3"),
                u_c4: gl.get_uniform_location(program, "u_c4"),
            }
        };

        Some(Self {
            program,
            vao,
            locs,
            destroyed: false,
        })
    }

    /// Render the Metapy SDF jelly fullscreen triangle into the currently active viewport.
    /// Saves and restores GL program, VAO, blend, depth, and cull states cleanly.
    pub fn paint(&self, gl: &glow::Context, uniforms: MetapyUniforms) {
        if self.destroyed || uniforms.size_px[0] < 1.0 || uniforms.size_px[1] < 1.0 {
            return;
        }

        // SAFETY: All calls operate on the active OpenGL context `gl` with valid `self.program`
        // and `self.vao` handles; prior GL state is saved and restored before returning.
        unsafe {
            let prev_program = gl.get_parameter_program(glow::CURRENT_PROGRAM);
            let prev_vao = gl.get_parameter_vertex_array(glow::VERTEX_ARRAY_BINDING);
            let prev_blend = gl.is_enabled(glow::BLEND);
            let prev_depth = gl.is_enabled(glow::DEPTH_TEST);
            let prev_cull = gl.is_enabled(glow::CULL_FACE);
            let prev_src_rgb = gl.get_parameter_i32(glow::BLEND_SRC_RGB) as u32;
            let prev_dst_rgb = gl.get_parameter_i32(glow::BLEND_DST_RGB) as u32;
            let prev_src_a = gl.get_parameter_i32(glow::BLEND_SRC_ALPHA) as u32;
            let prev_dst_a = gl.get_parameter_i32(glow::BLEND_DST_ALPHA) as u32;

            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE);
            gl.enable(glow::BLEND);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);

            gl.use_program(Some(self.program));
            gl.bind_vertex_array(Some(self.vao));

            gl.uniform_2_f32(
                self.locs.u_size.as_ref(),
                uniforms.size_px[0],
                uniforms.size_px[1],
            );
            gl.uniform_1_f32(self.locs.u_time.as_ref(), uniforms.time_s);
            gl.uniform_2_f32(
                self.locs.u_squash.as_ref(),
                uniforms.squash[0],
                uniforms.squash[1],
            );
            gl.uniform_2_f32(
                self.locs.u_offset.as_ref(),
                uniforms.offset[0],
                uniforms.offset[1],
            );
            gl.uniform_1_f32(self.locs.u_energy.as_ref(), uniforms.energy);
            gl.uniform_1_f32(self.locs.u_wrong_tint.as_ref(), uniforms.wrong_tint);
            gl.uniform_1_f32(self.locs.u_locked.as_ref(), uniforms.locked);
            gl.uniform_1_f32(self.locs.u_dark_mode.as_ref(), uniforms.dark_mode);
            gl.uniform_1_f32(self.locs.u_colorkey.as_ref(), uniforms.colorkey);
            gl.uniform_3_f32(
                self.locs.u_c1.as_ref(),
                uniforms.c1[0],
                uniforms.c1[1],
                uniforms.c1[2],
            );
            gl.uniform_3_f32(
                self.locs.u_c2.as_ref(),
                uniforms.c2[0],
                uniforms.c2[1],
                uniforms.c2[2],
            );
            gl.uniform_3_f32(
                self.locs.u_c3.as_ref(),
                uniforms.c3[0],
                uniforms.c3[1],
                uniforms.c3[2],
            );
            gl.uniform_3_f32(
                self.locs.u_c4.as_ref(),
                uniforms.c4[0],
                uniforms.c4[1],
                uniforms.c4[2],
            );

            gl.draw_arrays(glow::TRIANGLES, 0, 3);

            gl.bind_vertex_array(prev_vao);
            gl.use_program(prev_program);
            gl.blend_func_separate(prev_src_rgb, prev_dst_rgb, prev_src_a, prev_dst_a);
            if !prev_blend {
                gl.disable(glow::BLEND);
            }
            if prev_depth {
                gl.enable(glow::DEPTH_TEST);
            }
            if prev_cull {
                gl.enable(glow::CULL_FACE);
            }
        }
    }

    /// Release GPU resources owned by this renderer. Safe to call more than once.
    pub fn destroy(&mut self, gl: &glow::Context) {
        if self.destroyed {
            return;
        }
        self.destroyed = true;
        // SAFETY: `self.program` and `self.vao` were created on `gl` and are destroyed at most once.
        unsafe {
            gl.delete_vertex_array(self.vao);
            gl.delete_program(self.program);
        }
    }
}

fn compile_shader(gl: &glow::Context, shader_type: u32, src: &str) -> Option<glow::Shader> {
    // SAFETY: `gl` is a valid active OpenGL context and `src` is valid UTF-8 GLSL source.
    unsafe {
        let Ok(shader) = gl.create_shader(shader_type) else {
            eprintln!("MetaPouch: failed to allocate shader object");
            return None;
        };
        gl.shader_source(shader, src);
        gl.compile_shader(shader);
        if !gl.get_shader_compile_status(shader) {
            let log = gl.get_shader_info_log(shader);
            eprintln!("MetaPouch: Metapy shader compile failed: {log}");
            gl.delete_shader(shader);
            return None;
        }
        Some(shader)
    }
}

/// Render the full interactive Metapy mascot widget inside `rect`.
///
/// Automatically handles click response (triggering [`MetapyPhysics::poke`] and a small droplet
/// burst). Uses the hardware `glow` SDF shader when `gl_renderer` is `Some`, otherwise falls back
/// seamlessly to a soft translucent `egui::Painter` teardrop jelly silhouette.
pub fn show_metapy_widget(
    ui: &mut Ui,
    rect: Rect,
    mood: JellyMood,
    state: MetapyVisualState,
    phys: &mut MetapyPhysics,
    gl_renderer: Option<&Arc<Mutex<MetapyGlRenderer>>>,
    dark_mode: bool,
) -> egui::Response {
    let response = ui
        .allocate_rect(rect, Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        phys.poke();
        phys.spawn_droplets(4, true, mood);
    }

    if !rect.is_positive() {
        return response;
    }

    let painter = ui.painter_at(rect);
    let (primary, secondary, ring) = mood_accent(mood);

    // 1. Ambient radial halo behind Metapy (smooth Gaussian-like premultiplied Mesh)
    paint_ambient_halo(&painter, rect, primary, secondary, phys, dark_mode);

    // 2. Pulsing acoustic rings while busy
    if state.is_busy() {
        paint_acoustic_rings(&painter, rect, primary, ring, phys.time_s());
    }

    // 3. Soft amber shield ring behind jelly when Locked
    if state == MetapyVisualState::Locked {
        paint_locked_shield_ring(&painter, rect, phys.time_s());
    }

    // 4. Soft elliptical contact shadow beneath the bottom cushion
    paint_contact_shadow(&painter, rect, phys, dark_mode);

    // 5. Liquid-jelly body via OpenGL SDF shader OR smooth Painter fallback
    let ppp = ui.ctx().pixels_per_point().max(1.0);
    let size_px = [rect.width() * ppp, rect.height() * ppp];
    if let Some(gl_arc) = gl_renderer {
        let uniforms = phys.uniforms(size_px, state, dark_mode, false);
        let renderer = Arc::clone(gl_arc);
        let callback = egui_glow::CallbackFn::new(move |_info, glow_painter| {
            if let Ok(guard) = renderer.lock() {
                guard.paint(glow_painter.gl().as_ref(), uniforms);
            }
        });
        painter.add(PaintCallback {
            rect,
            callback: Arc::new(callback),
        });
    } else {
        paint_fallback_jelly(&painter, rect, phys, state, dark_mode, false);
    }

    // 6. Floating droplets around the jelly body
    paint_droplets(&painter, rect, phys);

    // 7. Expressive Metapy face overlay locked to the jelly squash/stretch coordinate frame
    paint_metapy_face(&painter, rect, phys, state);

    // 8. `AES-256` pill badge at the lower front when Locked
    if state == MetapyVisualState::Locked {
        paint_locked_pill(&painter, rect, dark_mode);
    }

    response
}

/// Render a crisp, opaque-edged Metapy mascot tailored for the Windows color-keyed
/// Explorer overlay (no translucent outer halo/shadow that would fringe against `#000000`).
pub fn show_metapy_overlay_widget(
    ui: &mut Ui,
    rect: Rect,
    mood: JellyMood,
    state: MetapyVisualState,
    phys: &mut MetapyPhysics,
    gl_renderer: Option<&Arc<Mutex<MetapyGlRenderer>>>,
    dark_mode: bool,
) -> egui::Response {
    let response = ui
        .allocate_rect(rect, Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        phys.poke();
        phys.spawn_droplets(4, true, mood);
    }

    if !rect.is_positive() {
        return response;
    }

    let painter = ui.painter_at(rect);
    let ppp = ui.ctx().pixels_per_point().max(1.0);
    let size_px = [rect.width() * ppp, rect.height() * ppp];
    if let Some(gl_arc) = gl_renderer {
        let uniforms = phys.uniforms(size_px, state, dark_mode, true);
        let renderer = Arc::clone(gl_arc);
        let callback = egui_glow::CallbackFn::new(move |_info, glow_painter| {
            if let Ok(guard) = renderer.lock() {
                guard.paint(glow_painter.gl().as_ref(), uniforms);
            }
        });
        painter.add(PaintCallback {
            rect,
            callback: Arc::new(callback),
        });
    } else {
        paint_fallback_jelly(&painter, rect, phys, state, dark_mode, true);
    }
    paint_droplets(&painter, rect, phys);
    paint_metapy_face(&painter, rect, phys, state);
    response
}

fn metapy_to_screen(pt: [f32; 2], rect: Rect, phys: &MetapyPhysics) -> Pos2 {
    let half = rect.width().min(rect.height()) * 0.5;
    let pivot_y = -0.50_f32;
    let sx = phys.sx.max(0.35);
    let sy = phys.sy.max(0.35);
    let x = pt[0] * sx + phys.ox;
    let y = (pt[1] - pivot_y) * sy + pivot_y + phys.oy;
    Pos2::new(rect.center().x + x * half, rect.center().y - y * half)
}

fn paint_ambient_halo(
    painter: &Painter,
    rect: Rect,
    primary: Color32,
    secondary: Color32,
    phys: &MetapyPhysics,
    dark_mode: bool,
) {
    let center = metapy_to_screen([0.0, -0.05], rect, phys);
    let half = rect.width().min(rect.height()) * 0.5;
    let pulse = 1.0 + (phys.time_s * 2.1).sin() * 0.04;
    let radius = half * 0.96 * pulse;
    if radius <= 1.0 {
        return;
    }

    let k_center = (if dark_mode { 0.20 } else { 0.14 } + phys.energy * 0.06).clamp(0.0, 0.32);
    let k_mid = k_center * 0.30;
    let premul = |col: Color32, k: f32| -> Color32 {
        Color32::from_rgba_premultiplied(
            (col.r() as f32 * k).round() as u8,
            (col.g() as f32 * k).round() as u8,
            (col.b() as f32 * k).round() as u8,
            (255.0 * k).round() as u8,
        )
    };

    let c_center = premul(primary, k_center);
    let c_mid = premul(lerp_color(primary, secondary, 0.55), k_mid);

    let segs: u32 = 32;
    let mut mesh = Mesh::default();
    mesh.vertices.push(Vertex {
        pos: center,
        uv: WHITE_UV,
        color: c_center,
    });
    for i in 0..segs {
        let a = (i as f32 / segs as f32) * std::f32::consts::TAU;
        let dir = Vec2::new(a.cos(), a.sin());
        mesh.vertices.push(Vertex {
            pos: center + dir * (radius * 0.50),
            uv: WHITE_UV,
            color: c_mid,
        });
    }
    for i in 0..segs {
        let a = (i as f32 / segs as f32) * std::f32::consts::TAU;
        let dir = Vec2::new(a.cos(), a.sin());
        mesh.vertices.push(Vertex {
            pos: center + dir * radius,
            uv: WHITE_UV,
            color: Color32::TRANSPARENT,
        });
    }

    for i in 0..segs {
        let next = (i + 1) % segs;
        let m0 = 1 + i;
        let m1 = 1 + next;
        let r0 = 1 + segs + i;
        let r1 = 1 + segs + next;
        mesh.indices.extend_from_slice(&[0, m0, m1]);
        mesh.indices.extend_from_slice(&[m0, r0, m1]);
        mesh.indices.extend_from_slice(&[m1, r0, r1]);
    }

    painter.add(Shape::mesh(mesh));
}

fn paint_acoustic_rings(
    painter: &Painter,
    rect: Rect,
    primary: Color32,
    ring: Color32,
    time_s: f32,
) {
    let center = rect.center();
    let half = rect.width().min(rect.height()) * 0.5;
    for i in 0..3 {
        let phase = (time_s * 0.85 + i as f32 * 0.333).fract();
        let radius = half * (0.56 + phase * 0.42);
        let alpha = ((1.0 - phase) * 145.0) as u8;
        let col = lerp_color(primary, ring, phase);
        painter.circle_stroke(
            center,
            radius,
            Stroke::new(
                2.0 - phase * 0.9,
                Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), alpha),
            ),
        );
    }
}

fn paint_locked_shield_ring(painter: &Painter, rect: Rect, time_s: f32) {
    let center = rect.center();
    let half = rect.width().min(rect.height()) * 0.5;
    let pulse = 0.72 + (time_s * 2.4).sin() * 0.025;
    let amber = Color32::from_rgb(0xFB, 0xBF, 0x24);
    painter.circle_stroke(
        center,
        half * pulse,
        Stroke::new(
            2.2_f32,
            Color32::from_rgba_unmultiplied(amber.r(), amber.g(), amber.b(), 150),
        ),
    );
    painter.circle_stroke(
        center,
        half * (pulse + 0.07),
        Stroke::new(
            1.1_f32,
            Color32::from_rgba_unmultiplied(amber.r(), amber.g(), amber.b(), 65),
        ),
    );
}

fn paint_locked_pill(painter: &Painter, rect: Rect, dark_mode: bool) {
    let half = rect.width().min(rect.height()) * 0.5;
    let center = Pos2::new(rect.center().x, rect.center().y + half * 0.64);
    let pill_size = Vec2::new((half * 0.82).max(58.0), (half * 0.24).max(18.0));
    let pill_rect = Rect::from_center_size(center, pill_size);
    let bg = if dark_mode {
        Color32::from_rgba_unmultiplied(0x2D, 0x20, 0x0C, 225)
    } else {
        Color32::from_rgba_unmultiplied(0xFE, 0xF3, 0xC7, 238)
    };
    let fg = if dark_mode {
        Color32::from_rgb(0xFC, 0xD3, 0x4D)
    } else {
        Color32::from_rgb(0x92, 0x40, 0x0E)
    };
    let border = Color32::from_rgb(0xF5, 0x9E, 0x0B);
    let cr = CornerRadius::same((pill_size.y * 0.5) as u8);
    painter.rect_filled(pill_rect, cr, bg);
    painter.rect_stroke(
        pill_rect,
        cr,
        Stroke::new(1.1_f32, border),
        egui::StrokeKind::Inside,
    );
    painter.text(
        center,
        Align2::CENTER_CENTER,
        "AES-256",
        FontId::proportional((half * 0.135).clamp(9.5, 13.0)),
        fg,
    );
}

fn paint_contact_shadow(painter: &Painter, rect: Rect, phys: &MetapyPhysics, dark_mode: bool) {
    let unit = rect.width().min(rect.height()) / 2.64;
    let lift = phys.oy.max(0.0);
    let shadow_center = Pos2::new(
        rect.center().x + phys.ox * unit * 0.5,
        rect.center().y + unit * 0.55,
    );
    let scale = (1.0 + phys.oy * 0.4).max(0.5) * phys.sx;
    let rx = unit * 0.50 * scale;
    let ry = unit * 0.09;
    let alpha = if dark_mode {
        (102.0 * (1.0 - lift * 0.85)).clamp(20.0, 102.0) as u8
    } else {
        (56.0 * (1.0 - lift * 0.85)).clamp(12.0, 56.0) as u8
    };
    painter.add(EllipseShape::filled(
        shadow_center,
        Vec2::new(rx, ry),
        Color32::from_rgba_unmultiplied(0x16, 0x0A, 0x1E, alpha),
    ));
}

fn paint_fallback_jelly(
    painter: &Painter,
    rect: Rect,
    phys: &MetapyPhysics,
    state: MetapyVisualState,
    _dark_mode: bool,
    opaque_colorkey: bool,
) {
    let unit = rect.width().min(rect.height()) / 2.64;
    let (c1, c2, c3, _c4) = phys.colors();
    let body_alpha = if opaque_colorkey { 255 } else { 232 };
    let mut base = rgb_f32_to_color32(c1, body_alpha);
    let mid = rgb_f32_to_color32(c2, body_alpha);
    let light = rgb_f32_to_color32(c3, if opaque_colorkey { 255 } else { 215 });
    if phys.wrong_tint > 0.01 {
        base = lerp_color(
            base,
            Color32::from_rgb(0xFF, 0x3D, 0x61),
            phys.wrong_tint * 0.48,
        );
    }

    let to_pt = |lx: f32, ly: f32| -> Pos2 {
        Pos2::new(
            rect.center().x + (phys.ox + lx * phys.sx) * unit,
            rect.center().y - (phys.oy + ly * phys.sy) * unit,
        )
    };

    // Plump wide-cheeked mochi-jelly silhouette matching the HTML SDF proportions (~1.3:1 wide)
    let segs: usize = 48;
    let sway = (phys.time_s * 2.2).sin() * 0.032;
    let center_pos = to_pt(0.0, -0.06);
    let center_col = lerp_color(mid, light, 0.72);

    let mut mesh = Mesh::default();
    mesh.vertices.push(Vertex {
        pos: center_pos,
        uv: WHITE_UV,
        color: center_col,
    });

    let mut rim_pts = Vec::with_capacity(segs);
    for i in 0..segs {
        let t = (i as f32 / segs as f32) * std::f32::consts::TAU;
        let s = t.sin();
        let c = t.cos();
        let h = (s + 1.0) * 0.5;
        let cheek = 1.0 + (1.0 - h).powf(1.3) * 0.14;
        let x = c * 0.65 * cheek;
        // Soft flattened bottom cushion + gentle rounded mochi dome
        let y = if s < 0.0 {
            -0.06 + s * 0.44
        } else {
            -0.06 + s * 0.52
        };
        let pos = to_pt(x, y);
        let v_col = lerp_color(base, mid, h * 0.65);
        mesh.vertices.push(Vertex {
            pos,
            uv: WHITE_UV,
            color: v_col,
        });
        rim_pts.push(pos);
    }
    for i in 0..segs {
        let a = (i + 1) as u32;
        let b = ((i + 1) % segs + 1) as u32;
        mesh.indices.extend_from_slice(&[0, a, b]);
    }
    painter.add(Shape::mesh(mesh));

    // Soft rounded top droplet nub
    painter.add(EllipseShape::filled(
        to_pt(sway, 0.44),
        Vec2::new(unit * 0.14 * phys.sx, unit * 0.18 * phys.sy),
        lerp_color(mid, light, 0.38),
    ));

    // Inner bright belly & caustic glow
    let inner_col = if opaque_colorkey {
        lerp_color(center_col, Color32::WHITE, 0.35)
    } else {
        Color32::from_rgba_unmultiplied(light.r(), light.g(), light.b(), 135)
    };
    painter.add(EllipseShape::filled(
        to_pt(0.0, -0.18),
        Vec2::new(unit * 0.46 * phys.sx, unit * 0.28 * phys.sy),
        inner_col,
    ));

    // Top-left dewdrop specular highlights matching HTML
    painter.add(EllipseShape::filled(
        to_pt(-0.25, 0.18),
        Vec2::new(unit * 0.12 * phys.sx, unit * 0.072 * phys.sy),
        Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 210),
    ));
    painter.circle_filled(
        to_pt(-0.12, 0.31),
        (unit * 0.042).max(1.5),
        Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 200),
    );

    if state == MetapyVisualState::Locked {
        let amber = Color32::from_rgb(0xFB, 0xBF, 0x24);
        painter.add(Shape::closed_line(
            rim_pts,
            Stroke::new(
                2.0_f32,
                Color32::from_rgba_unmultiplied(amber.r(), amber.g(), amber.b(), 190),
            ),
        ));
    }
}

fn paint_droplets(painter: &Painter, rect: Rect, phys: &MetapyPhysics) {
    let half = rect.width().min(rect.height()) * 0.5;
    for d in &phys.droplets {
        let t = (d.life / d.max_life).clamp(0.0, 1.0);
        let pos = Pos2::new(
            rect.center().x + (d.x + phys.ox * 0.35) * half,
            rect.center().y - (d.y + phys.oy * 0.35) * half,
        );
        let col = rgb_f32_to_color32(d.color, (t * 210.0) as u8);
        let r = (d.radius * half * (0.55 + t * 0.55)).max(1.5);
        painter.circle_filled(pos, r, col);
        painter.circle_filled(
            pos + Vec2::new(-r * 0.28, -r * 0.28),
            r * 0.34,
            Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, (t * 170.0) as u8),
        );
    }
}

fn paint_metapy_face(
    painter: &Painter,
    rect: Rect,
    phys: &MetapyPhysics,
    state: MetapyVisualState,
) {
    let unit = rect.width().min(rect.height()) / 2.64;
    let body_cx = rect.center().x + phys.ox * unit;
    let body_cy = rect.center().y - phys.oy * unit;
    let face_x = body_cx + phys.eye_x * unit * 0.11;
    let face_y = body_cy + phys.eye_y * unit * 0.07 + unit * 0.08 * phys.sy;
    let sep = unit * 0.195 * phys.sx;

    let ink = Color32::from_rgba_unmultiplied(44, 22, 54, 232);
    let mouth_ink = Color32::from_rgba_unmultiplied(52, 26, 62, 215);
    let blush_col = Color32::from_rgba_unmultiplied(255, 110, 148, 96);

    // Rosy cheek blushes
    let blush_r = Vec2::new(unit * 0.086 * phys.sx, unit * 0.050 * phys.sx);
    let blush_y = face_y + unit * 0.070 * phys.sy;
    let blush_dx = sep + unit * 0.105 * phys.sx;
    painter.add(EllipseShape::filled(
        Pos2::new(face_x - blush_dx, blush_y),
        blush_r,
        blush_col,
    ));
    painter.add(EllipseShape::filled(
        Pos2::new(face_x + blush_dx, blush_y),
        blush_r,
        blush_col,
    ));

    let left_eye = Pos2::new(face_x - sep, face_y);
    let right_eye = Pos2::new(face_x + sep, face_y);
    let eye_stroke = Stroke::new((unit * 0.030).max(1.8), ink);
    let is_happy = state == MetapyVisualState::Done || phys.is_happy();

    if phys.wrong_tint > 0.15 {
        // Flinching `> <` eyes
        paint_chevron_eye(painter, left_eye, unit * 0.058, true, eye_stroke);
        paint_chevron_eye(painter, right_eye, unit * 0.058, false, eye_stroke);
    } else if is_happy {
        // Joyful `^ ^` curved happy eyes
        paint_happy_arc_eye(painter, left_eye, unit * 0.058 * phys.sx, eye_stroke);
        paint_happy_arc_eye(painter, right_eye, unit * 0.058 * phys.sx, eye_stroke);
    } else {
        // Soft dark-plum oval eyes with natural blink & single crisp white catchlight
        let open = (1.0 - phys.blink).clamp(0.12, 1.0);
        let eye_rx = unit * 0.056 * phys.sx;
        let eye_ry = (unit * 0.068 * phys.sy * open).max(1.2);
        painter.add(EllipseShape::filled(
            left_eye,
            Vec2::new(eye_rx, eye_ry),
            ink,
        ));
        painter.add(EllipseShape::filled(
            right_eye,
            Vec2::new(eye_rx, eye_ry),
            ink,
        ));
        if open > 0.45 {
            let catch_r = (unit * 0.019).max(1.0);
            let catch_off = Vec2::new(-eye_rx * 0.28, -eye_ry * 0.28);
            let catch_col = Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 242);
            painter.circle_filled(left_eye + catch_off, catch_r, catch_col);
            painter.circle_filled(right_eye + catch_off, catch_r, catch_col);
        }
    }

    // Dainty expressive mouth matching HTML proportions
    let my = face_y + unit * 0.092 * phys.sy;
    let mouth_c = Pos2::new(face_x, my);
    let mouth_stroke = Stroke::new((unit * 0.022).max(1.4), mouth_ink);
    if phys.wrong_tint > 0.15 {
        let w = unit * 0.056;
        let h = unit * 0.022;
        let pts = vec![
            mouth_c + Vec2::new(-w, 0.0),
            mouth_c + Vec2::new(-w * 0.35, -h),
            mouth_c + Vec2::new(w * 0.35, h),
            mouth_c + Vec2::new(w, 0.0),
        ];
        painter.add(Shape::line(pts, mouth_stroke));
    } else if state.is_busy() {
        let r = (unit * 0.030).max(1.8);
        painter.circle_filled(mouth_c, r, Color32::from_rgb(0xFF, 0x6E, 0x99));
        painter.circle_stroke(mouth_c, r, mouth_stroke);
    } else if state == MetapyVisualState::Locked {
        let w = unit * 0.038;
        painter.line_segment(
            [mouth_c + Vec2::new(-w, 0.0), mouth_c + Vec2::new(w, 0.0)],
            mouth_stroke,
        );
    } else if phys.speaking {
        let open = ((phys.time_s * 13.0).sin() * 0.5 + 0.5).powf(1.35);
        let rx = (unit * (0.042 - open * 0.008) * phys.sx).max(1.8);
        let ry = (unit * (0.014 + open * 0.040) * phys.sy).max(1.5);
        painter.add(EllipseShape {
            center: mouth_c,
            radius: Vec2::new(rx, ry),
            fill: Color32::from_rgb(0xFF, 0x6E, 0x99),
            stroke: mouth_stroke,
        });
        if open > 0.35 {
            painter.add(EllipseShape::filled(
                mouth_c + Vec2::new(0.0, ry * 0.34),
                Vec2::new(rx * 0.62, ry * 0.40),
                Color32::from_rgb(0xFF, 0xA8, 0xC2),
            ));
        }
    } else {
        let segs = 12usize;
        let r = unit * if is_happy { 0.058 } else { 0.048 };
        let arc_c = Pos2::new(face_x, my - unit * 0.022);
        let a0 = std::f32::consts::PI * 0.18;
        let a1 = std::f32::consts::PI * 0.82;
        let pts: Vec<Pos2> = (0..=segs)
            .map(|i| {
                let t = i as f32 / segs as f32;
                let a = a0 + (a1 - a0) * t;
                Pos2::new(arc_c.x + a.cos() * r, arc_c.y + a.sin() * r)
            })
            .collect();
        painter.add(Shape::line(pts, mouth_stroke));
    }
}

fn paint_happy_arc_eye(painter: &Painter, center: Pos2, size: f32, stroke: Stroke) {
    let segs = 8usize;
    let pts: Vec<Pos2> = (0..=segs)
        .map(|i| {
            let t = i as f32 / segs as f32;
            let x = (t - 0.5) * 2.0 * size;
            let y = -(t * std::f32::consts::PI).sin() * size * 0.62;
            center + Vec2::new(x, y + size * 0.22)
        })
        .collect();
    painter.add(Shape::line(pts, stroke));
}

fn paint_chevron_eye(
    painter: &Painter,
    center: Pos2,
    size: f32,
    point_right: bool,
    stroke: Stroke,
) {
    let dir = if point_right { 1.0 } else { -1.0 };
    let pts = vec![
        center + Vec2::new(-dir * size * 0.7, -size * 0.55),
        center + Vec2::new(dir * size * 0.65, 0.0),
        center + Vec2::new(-dir * size * 0.7, size * 0.55),
    ];
    painter.add(Shape::line(pts, stroke));
}

/// Content and styling for Metapy's floating speech bubble and handheld waving signboard.
pub struct MetapyAdProps<'a> {
    pub speech_text: &'a str,
    pub panel_title: &'a str,
    pub panel_sub: &'a str,
    pub close_tooltip: &'a str,
    pub panel_tooltip: &'a str,
    pub dark_mode: bool,
    pub reveal: f32,
    pub remaining_frac: Option<f32>,
}

/// Render Metapy's floating frosted speech bubble above its head and a waving wooden-stick
/// Render a minimal frosted speech bubble above Metapy for playful interaction quips
/// (no close button, countdown bar, or signboard).
pub fn paint_metapy_speech_bubble(
    ui: &Ui,
    metapy_rect: Rect,
    mood: JellyMood,
    phys: &MetapyPhysics,
    text: &str,
    dark_mode: bool,
) {
    let unit = metapy_rect.width().min(metapy_rect.height()) / 2.64;
    let body_cx = metapy_rect.center().x + phys.ox * unit;
    let body_cy = metapy_rect.center().y - phys.oy * unit;
    let (accent_a, _accent_b, _ring) = mood_accent(mood);
    let container = ui.max_rect();

    let bob = (phys.time_s * 3.0).sin() * 2.0;
    let text_color = if dark_mode {
        Color32::from_rgb(0xF8, 0xFA, 0xFC)
    } else {
        Color32::from_rgb(0x1E, 0x1B, 0x2E)
    };
    let wrap_w = (container.width() - 48.0).clamp(130.0, 260.0);
    let painter = ui.painter();
    let galley = painter.layout(
        text.to_owned(),
        FontId::proportional(12.2),
        text_color,
        wrap_w,
    );
    let bw = (galley.size().x + 28.0).clamp(84.0, (container.width() - 12.0).max(120.0));
    let bh = (galley.size().y + 16.0).max(32.0);
    let bubble_bottom = body_cy - unit * 1.12 + bob;
    let bubble_top = bubble_bottom - bh;
    let min_cx = container.left() + 6.0 + bw * 0.5;
    let max_cx = container.right() - 6.0 - bw * 0.5;
    let bubble_cx = if min_cx <= max_cx {
        body_cx.clamp(min_cx, max_cx)
    } else {
        container.center().x
    };
    let bubble_rect = Rect::from_min_max(
        Pos2::new(bubble_cx - bw * 0.5, bubble_top),
        Pos2::new(bubble_cx + bw * 0.5, bubble_bottom),
    );

    let bubble_bg = if dark_mode {
        Color32::from_rgba_unmultiplied(0x16, 0x18, 0x2E, 238)
    } else {
        Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 246)
    };
    let bubble_border =
        Color32::from_rgba_unmultiplied(accent_a.r(), accent_a.g(), accent_a.b(), 165);
    let cr = CornerRadius::same(15);
    painter.rect_filled(
        bubble_rect.translate(Vec2::new(0.0, 3.0)),
        cr,
        Color32::from_rgba_unmultiplied(0x0A, 0x06, 0x14, if dark_mode { 84 } else { 28 }),
    );
    painter.rect_filled(bubble_rect, cr, bubble_bg);
    painter.rect_stroke(
        bubble_rect,
        cr,
        Stroke::new(1.2_f32, bubble_border),
        egui::StrokeKind::Inside,
    );

    let tail_x = body_cx.clamp(bubble_rect.left() + 14.0, bubble_rect.right() - 14.0);
    let tail_l = Pos2::new(tail_x - 6.0, bubble_bottom - 1.2);
    let tail_r = Pos2::new(tail_x + 6.0, bubble_bottom - 1.2);
    let tail_tip = Pos2::new(tail_x, bubble_bottom + 7.5);
    painter.add(Shape::convex_polygon(
        vec![tail_l, tail_r, tail_tip],
        bubble_bg,
        Stroke::NONE,
    ));
    painter.line_segment([tail_l, tail_tip], Stroke::new(1.2_f32, bubble_border));
    painter.line_segment([tail_r, tail_tip], Stroke::new(1.2_f32, bubble_border));

    let text_pos = Pos2::new(
        bubble_rect.center().x - galley.size().x * 0.5,
        bubble_rect.center().y - galley.size().y * 0.5,
    );
    painter.galley(text_pos, galley, text_color);
}

/// signboard gripped by a squishy jelly paw on its right side.
///
/// Uses the parent `ui.painter()` so props float freely outside `metapy_rect`.
/// Returns `(panel_click_response, dismiss_clicked)`.
pub fn paint_metapy_ad_props(
    ui: &mut Ui,
    metapy_rect: Rect,
    mood: JellyMood,
    phys: &MetapyPhysics,
    props: &MetapyAdProps<'_>,
) -> (egui::Response, bool) {
    let rev = props.reveal.clamp(0.0, 1.0);
    let unit = metapy_rect.width().min(metapy_rect.height()) / 2.64;
    let body_cx = metapy_rect.center().x + phys.ox * unit;
    let body_cy = metapy_rect.center().y - phys.oy * unit;
    let (accent_a, accent_b, _ring) = mood_accent(mood);
    let container = ui.max_rect();

    // --- A. Floating Frosted Speech Bubble ABOVE Metapy ---
    let bob = (phys.time_s * 2.6).sin() * 2.4 + (1.0 - rev) * 14.0;
    let text_color = if props.dark_mode {
        Color32::from_rgb(0xF8, 0xFA, 0xFC)
    } else {
        Color32::from_rgb(0x1E, 0x1B, 0x2E)
    };
    let text_alpha = (255.0 * rev).round() as u8;
    let text_color_a =
        Color32::from_rgba_unmultiplied(text_color.r(), text_color.g(), text_color.b(), text_alpha);
    let wrap_w = (container.width() - 56.0).clamp(140.0, 290.0);
    let speech_galley = ui.painter().layout(
        props.speech_text.to_owned(),
        FontId::proportional(12.2),
        text_color_a,
        wrap_w,
    );
    let bw = (speech_galley.size().x + 42.0).clamp(120.0, (container.width() - 12.0).max(140.0));
    let bh = (speech_galley.size().y
        + if props.remaining_frac.is_some() {
            20.0
        } else {
            16.0
        })
    .max(34.0);
    let bubble_bottom = body_cy - unit * 1.12 + bob;
    let bubble_top = bubble_bottom - bh;
    let min_cx = container.left() + 6.0 + bw * 0.5;
    let max_cx = container.right() - 6.0 - bw * 0.5;
    let bubble_cx = if min_cx <= max_cx {
        body_cx.clamp(min_cx, max_cx)
    } else {
        container.center().x
    };
    let bubble_rect = Rect::from_min_max(
        Pos2::new(bubble_cx - bw * 0.5, bubble_top),
        Pos2::new(bubble_cx + bw * 0.5, bubble_bottom),
    );

    // Reserve interaction rects before painting visuals
    let bubble_resp = ui.interact(
        bubble_rect,
        ui.id().with("metapy_ad_bubble"),
        Sense::click(),
    );
    let close_center = Pos2::new(bubble_rect.right() - 13.0, bubble_rect.center().y);
    let close_rect = Rect::from_center_size(close_center, Vec2::splat(16.0));
    let close_resp = ui
        .interact(close_rect, ui.id().with("metapy_ad_close"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(props.close_tooltip);
    let mut dismiss_clicked = close_resp.clicked() || bubble_resp.secondary_clicked();

    // --- B. Handheld Waving Signboard ("판넬") + Squishy Jelly Paw ---
    let hand_pos = Pos2::new(
        body_cx + unit * 1.12 * phys.sx,
        body_cy + unit * 0.24 * phys.sy,
    );
    let wave_angle = if phys.speaking {
        0.22 + (phys.time_s * 5.2).sin() * 0.09
    } else {
        0.18 + (phys.time_s * 1.9).sin() * 0.04
    };
    let right_dir = Vec2::new(wave_angle.cos(), wave_angle.sin());
    let down_dir = Vec2::new(-wave_angle.sin(), wave_angle.cos());
    let up_dir = -down_dir;

    let stick_bottom = hand_pos - up_dir * (unit * 0.22 * rev);
    let stick_top = hand_pos + up_dir * (unit * 0.26 * rev);
    let board_w = 94.0_f32 * rev;
    let board_h = 54.0_f32 * rev;
    let board_center = stick_top + up_dir * (board_h * 0.44);

    let panel_hit_rect =
        Rect::from_center_size(board_center, Vec2::new(board_w + 8.0, board_h + 8.0));
    let panel_resp = ui
        .interact(
            panel_hit_rect,
            ui.id().with("metapy_ad_panel"),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(props.panel_tooltip);
    if panel_resp.secondary_clicked() {
        dismiss_clicked = true;
    }

    let painter = ui.painter();

    // Paint speech bubble drop shadow, body, tail, text, and dismiss ×
    let bubble_bg = if props.dark_mode {
        Color32::from_rgba_unmultiplied(0x16, 0x18, 0x2E, (236.0 * rev).round() as u8)
    } else {
        Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, (244.0 * rev).round() as u8)
    };
    let bubble_border = Color32::from_rgba_unmultiplied(
        accent_a.r(),
        accent_a.g(),
        accent_a.b(),
        (155.0 * rev).round() as u8,
    );
    let cr = CornerRadius::same(16);
    let shadow_rect = bubble_rect.translate(Vec2::new(0.0, 4.0));
    painter.rect_filled(
        shadow_rect,
        cr,
        Color32::from_rgba_unmultiplied(
            0x0A,
            0x06,
            0x14,
            ((if props.dark_mode { 95.0 } else { 32.0 }) * rev).round() as u8,
        ),
    );
    painter.rect_filled(bubble_rect, cr, bubble_bg);
    painter.rect_stroke(
        bubble_rect,
        cr,
        Stroke::new(1.2_f32, bubble_border),
        egui::StrokeKind::Inside,
    );

    if let Some(rem) = props.remaining_frac {
        let bar_margin = 14.0_f32;
        let bar_w = (bubble_rect.width() - bar_margin * 2.0).max(20.0);
        let bar_y = bubble_rect.bottom() - 4.5;
        let track = Rect::from_min_size(
            Pos2::new(bubble_rect.left() + bar_margin, bar_y),
            Vec2::new(bar_w, 2.4),
        );
        painter.rect_filled(
            track,
            CornerRadius::same(1),
            Color32::from_rgba_unmultiplied(
                accent_a.r(),
                accent_a.g(),
                accent_a.b(),
                (46.0 * rev) as u8,
            ),
        );
        let fill_w = (bar_w * rem.clamp(0.0, 1.0)).max(0.0);
        if fill_w > 0.5 {
            let fill = Rect::from_min_size(track.min, Vec2::new(fill_w, 2.4));
            painter.rect_filled(
                fill,
                CornerRadius::same(1),
                Color32::from_rgba_unmultiplied(
                    accent_a.r(),
                    accent_a.g(),
                    accent_a.b(),
                    (220.0 * rev) as u8,
                ),
            );
        }
    }

    let tail_x = body_cx.clamp(bubble_rect.left() + 16.0, bubble_rect.right() - 16.0);
    let tail_l = Pos2::new(tail_x - 6.5, bubble_bottom - 1.2);
    let tail_r = Pos2::new(tail_x + 6.5, bubble_bottom - 1.2);
    let tail_tip = Pos2::new(tail_x, bubble_bottom + 8.5);
    painter.add(Shape::convex_polygon(
        vec![tail_l, tail_r, tail_tip],
        bubble_bg,
        Stroke::NONE,
    ));
    painter.line_segment([tail_l, tail_tip], Stroke::new(1.2_f32, bubble_border));
    painter.line_segment([tail_r, tail_tip], Stroke::new(1.2_f32, bubble_border));

    let text_area_w = bubble_rect.width() - 22.0;
    let text_y_offset = if props.remaining_frac.is_some() {
        -1.5
    } else {
        0.0
    };
    let text_pos = Pos2::new(
        bubble_rect.left() + (text_area_w - speech_galley.size().x) * 0.5 + 3.0,
        bubble_rect.center().y - speech_galley.size().y * 0.5 + text_y_offset,
    );
    painter.galley(text_pos, speech_galley, text_color_a);

    if close_resp.hovered() {
        painter.circle_filled(
            close_center,
            7.5,
            Color32::from_rgba_unmultiplied(accent_a.r(), accent_a.g(), accent_a.b(), 44),
        );
    }
    let close_fg = if close_resp.hovered() {
        text_color
    } else if props.dark_mode {
        Color32::from_rgba_unmultiplied(0xCB, 0xD5, 0xE1, 165)
    } else {
        Color32::from_rgba_unmultiplied(0x47, 0x55, 0x69, 175)
    };
    let xs = Stroke::new(1.2_f32, close_fg);
    painter.line_segment(
        [
            close_center + Vec2::new(-3.2, -3.2),
            close_center + Vec2::new(3.2, 3.2),
        ],
        xs,
    );
    painter.line_segment(
        [
            close_center + Vec2::new(-3.2, 3.2),
            close_center + Vec2::new(3.2, -3.2),
        ],
        xs,
    );

    // Paint wooden picket stick (behind paw)
    painter.line_segment(
        [stick_bottom, stick_top],
        Stroke::new(5.4_f32, Color32::from_rgb(0x8B, 0x5A, 0x3C)),
    );
    painter.line_segment(
        [stick_bottom, stick_top],
        Stroke::new(2.8_f32, Color32::from_rgb(0xD9, 0xA7, 0x7A)),
    );

    // Paint tilted rounded-rect signboard + drop shadow + glowing border
    let board_shadow_pts = rotated_rounded_rect_pts(
        board_center + Vec2::new(0.0, 3.0),
        right_dir,
        down_dir,
        board_w,
        board_h,
        10.0,
    );
    painter.add(Shape::convex_polygon(
        board_shadow_pts,
        Color32::from_rgba_unmultiplied(0x0A, 0x06, 0x14, if props.dark_mode { 110 } else { 42 }),
        Stroke::NONE,
    ));

    let base_board_bg = if props.dark_mode {
        Color32::from_rgb(0x1B, 0x1E, 0x38)
    } else {
        Color32::from_rgb(0xFF, 0xFD, 0xF9)
    };
    let board_bg = if panel_resp.hovered() {
        lerp_color(
            base_board_bg,
            accent_a,
            if props.dark_mode { 0.14 } else { 0.08 },
        )
    } else {
        base_board_bg
    };
    let board_border = lerp_color(accent_a, accent_b, 0.45);
    let board_pts =
        rotated_rounded_rect_pts(board_center, right_dir, down_dir, board_w, board_h, 10.0);
    painter.add(Shape::convex_polygon(
        board_pts,
        board_bg,
        Stroke::new(1.8_f32, board_border),
    ));

    // Thin top accent strip inside the signboard
    let strip_center = board_center + down_dir * (-board_h * 0.5 + 6.0);
    let strip_pts =
        rotated_rounded_rect_pts(strip_center, right_dir, down_dir, board_w - 18.0, 4.0, 2.0);
    painter.add(Shape::convex_polygon(
        strip_pts,
        Color32::from_rgba_unmultiplied(accent_a.r(), accent_a.g(), accent_a.b(), 185),
        Stroke::NONE,
    ));

    // Rotated sub-label & main title on the signboard
    if rev > 0.35 {
        let sub_galley = painter.layout_no_wrap(
            props.panel_sub.to_owned(),
            FontId::monospace(8.5 * rev.max(0.6)),
            accent_a,
        );
        let sub_pos = board_center
            + right_dir * (-sub_galley.size().x * 0.5)
            + down_dir * (-7.5 * rev - sub_galley.size().y * 0.5);
        let mut sub_shape = egui::epaint::TextShape::new(sub_pos, sub_galley, accent_a);
        sub_shape.angle = wave_angle;
        painter.add(Shape::Text(sub_shape));

        let title_color = if props.dark_mode {
            Color32::WHITE
        } else {
            Color32::from_rgb(0x22, 0x1A, 0x33)
        };
        let title_galley = painter.layout_no_wrap(
            props.panel_title.to_owned(),
            FontId::proportional(13.5 * rev.max(0.6)),
            title_color,
        );
        let title_pos = board_center
            + right_dir * (-title_galley.size().x * 0.5)
            + down_dir * (9.5 * rev - title_galley.size().y * 0.5);
        let mut title_shape = egui::epaint::TextShape::new(title_pos, title_galley, title_color);
        title_shape.angle = wave_angle;
        painter.add(Shape::Text(title_shape));
    }

    // Pulsing 4-point sparkles near signboard corners
    let sp1 = 0.72 + (phys.time_s * 4.0).sin() * 0.28;
    let sp2 = 0.72 + (phys.time_s * 4.0 + 1.8).sin() * 0.28;
    let sparkle_r_pos =
        board_center + right_dir * (board_w * 0.5 + 3.0) + down_dir * (-board_h * 0.5 + 2.0);
    let sparkle_l_pos =
        board_center + right_dir * (-board_w * 0.5 - 3.0) + down_dir * (-board_h * 0.5 - 1.0);
    paint_four_point_sparkle(
        painter,
        sparkle_r_pos,
        6.2 * sp1,
        Color32::from_rgb(0xFD, 0xE0, 0x47),
    );
    paint_four_point_sparkle(painter, sparkle_l_pos, 4.8 * sp2, accent_a);

    // Squishy jelly arm bridge + paw gripping ON TOP of the wooden stick
    let (c1, c2, _c3, _c4) = phys.colors();
    let arm_col = rgb_f32_to_color32(lerp_rgb(c1, c2, 0.5), 240);
    let paw_col = rgb_f32_to_color32(c2, 245);
    let rim_col = rgb_f32_to_color32(c1, 210);
    let arm_pos = Pos2::new(
        body_cx + unit * 0.87 * phys.sx,
        body_cy + unit * 0.23 * phys.sy,
    );
    painter.add(EllipseShape::filled(
        arm_pos,
        Vec2::new(unit * 0.29, unit * 0.095),
        arm_col,
    ));
    painter.add(EllipseShape {
        center: hand_pos,
        radius: Vec2::new(unit * 0.135, unit * 0.115),
        fill: paw_col,
        stroke: Stroke::new(1.2_f32, rim_col),
    });
    painter.circle_filled(
        hand_pos + Vec2::new(-3.0, -3.5),
        (unit * 0.032).max(1.8),
        Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 220),
    );

    (panel_resp, dismiss_clicked)
}

pub(crate) fn rotated_rounded_rect_pts(
    center: Pos2,
    right_dir: Vec2,
    down_dir: Vec2,
    w: f32,
    h: f32,
    r: f32,
) -> Vec<Pos2> {
    let hw = w * 0.5;
    let hh = h * 0.5;
    let r = r.min(hw).min(hh);
    let corners = [
        (hw - r, hh - r, 0.0_f32),
        (-hw + r, hh - r, std::f32::consts::FRAC_PI_2),
        (-hw + r, -hh + r, std::f32::consts::PI),
        (hw - r, -hh + r, 3.0 * std::f32::consts::FRAC_PI_2),
    ];
    let steps = 6usize;
    let mut pts = Vec::with_capacity(corners.len() * steps);
    for (cx, cy, a0) in corners {
        for i in 0..steps {
            let a = a0 + (i as f32 / (steps - 1) as f32) * std::f32::consts::FRAC_PI_2;
            let lx = cx + a.cos() * r;
            let ly = cy + a.sin() * r;
            pts.push(center + right_dir * lx + down_dir * ly);
        }
    }
    pts
}

pub(crate) fn paint_four_point_sparkle(
    painter: &Painter,
    center: Pos2,
    radius: f32,
    color: Color32,
) {
    let inner = radius * 0.28;
    let mut pts = Vec::with_capacity(8);
    for i in 0..8 {
        let a = (i as f32) * std::f32::consts::FRAC_PI_4;
        let r = if i % 2 == 0 { radius } else { inner };
        pts.push(center + Vec2::new(a.cos() * r, a.sin() * r));
    }
    painter.add(Shape::convex_polygon(pts, color, Stroke::NONE));
}

pub(crate) fn lerp_rgb(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

pub(crate) fn rgb_f32_to_color32(rgb: [f32; 3], alpha: u8) -> Color32 {
    let ch = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(ch(rgb[0]), ch(rgb[1]), ch(rgb[2]), alpha)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrong_password_causes_shake_and_tint() {
        let mut phys = MetapyPhysics::new(JellyMood::Blush);
        phys.trigger_wrong_password();
        assert!(phys.wrong_tint() > 0.9);
        assert!(phys.ox().abs() > 0.01);
        phys.step(
            0.016,
            MetapyVisualState::Locked,
            JellyMood::Blush,
            (0.0, 0.0),
        );
        assert!(phys.is_animating(MetapyVisualState::Locked));
        for _ in 0..80 {
            phys.step(0.02, MetapyVisualState::Idle, JellyMood::Blush, (0.0, 0.0));
        }
        assert!(phys.wrong_tint() < 0.05);
    }

    #[test]
    fn poke_and_done_hop_stay_bounded() {
        let mut phys = MetapyPhysics::new(JellyMood::Azure);
        phys.poke();
        phys.step(
            0.02,
            MetapyVisualState::Hover,
            JellyMood::Azure,
            (0.5, -0.3),
        );
        assert!(phys.sx() >= 0.74 && phys.sx() <= 1.32);
        assert!(phys.sy() >= 0.72 && phys.sy() <= 1.34);

        phys.trigger_done_hop(JellyMood::Aurora);
        assert!(phys.is_happy());
        assert!(phys.droplet_count() >= 12);
    }

    #[test]
    fn mood_colors_blend_smoothly_toward_target() {
        let mut phys = MetapyPhysics::new(JellyMood::Blush);
        let (target_c1, _, _, _) = JellyMood::Aurora.shader_colors();
        for _ in 0..60 {
            phys.step(0.03, MetapyVisualState::Idle, JellyMood::Aurora, (0.0, 0.0));
        }
        let (cur_c1, _, _, _) = phys.colors();
        assert!((cur_c1[0] - target_c1[0]).abs() < 0.02);
        assert!((cur_c1[1] - target_c1[1]).abs() < 0.02);
        assert!((cur_c1[2] - target_c1[2]).abs() < 0.02);
    }

    #[test]
    fn speaking_keeps_metapy_animating() {
        let mut phys = MetapyPhysics::new(JellyMood::Blush);
        assert!(!phys.is_speaking());
        phys.set_speaking(true);
        assert!(phys.is_speaking());
        assert!(phys.is_animating(MetapyVisualState::Idle));
        phys.set_speaking(false);
        assert!(!phys.is_speaking());
    }

    #[test]
    fn pet_and_celebrate_jump_stay_bounded() {
        let mut phys = MetapyPhysics::new(JellyMood::Peach);
        for _ in 0..10 {
            phys.pet(18.0, -12.0, JellyMood::Peach);
            phys.step(
                0.016,
                MetapyVisualState::Hover,
                JellyMood::Peach,
                (0.0, 0.0),
            );
        }
        assert!(phys.is_happy());
        assert!(phys.sx() >= 0.74 && phys.sx() <= 1.32);
        assert!(phys.sy() >= 0.72 && phys.sy() <= 1.34);
        assert!(phys.ox().abs() <= 0.32);

        phys.celebrate_jump(JellyMood::Aurora);
        assert!(phys.is_happy());
        assert!(phys.droplet_count() >= 10);
        phys.step(0.02, MetapyVisualState::Idle, JellyMood::Aurora, (0.0, 0.0));
        assert!(phys.sx() >= 0.74 && phys.sx() <= 1.32);
        assert!(phys.sy() >= 0.72 && phys.sy() <= 1.34);
    }
}
