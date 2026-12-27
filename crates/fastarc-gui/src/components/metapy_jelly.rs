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
uniform vec3 u_c1;
uniform vec3 u_c2;
uniform vec3 u_c3;
uniform vec3 u_c4;

float hash21(vec2 p) {
    p = fract(p * vec2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}

float vnoise(vec2 p) {
    vec2 i = floor(p);
    vec2 f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    float a = hash21(i);
    float b = hash21(i + vec2(1.0, 0.0));
    float c = hash21(i + vec2(0.0, 1.0));
    float d = hash21(i + vec2(1.0, 1.0));
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

float fbm(vec2 p) {
    float v = 0.0;
    float a = 0.5;
    mat2 rot = mat2(0.80, 0.60, -0.60, 0.80);
    for (int i = 0; i < 4; ++i) {
        v += a * vnoise(p);
        p = rot * p * 2.03 + vec2(1.7, 9.2);
        a *= 0.5;
    }
    return v;
}

float smin(float a, float b, float k) {
    float h = clamp(0.5 + 0.5 * (b - a) / k, 0.0, 1.0);
    return mix(b, a, h) - k * h * (1.0 - h);
}

float smax(float a, float b, float k) {
    return -smin(-a, -b, k);
}

float sdSegment(vec2 p, vec2 a, vec2 b) {
    vec2 pa = p - a;
    vec2 ba = b - a;
    float h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-5), 0.0, 1.0);
    return length(pa - ba * h);
}

float metapySdf(vec2 rawP) {
    vec2 p = rawP - u_offset;
    float pivotY = -0.50;
    p.y = (p.y - pivotY) / max(u_squash.y, 0.35) + pivotY;
    p.x /= max(u_squash.x, 0.35);

    // Subtle organic jelly breathing ripple
    float t = u_time;
    float amp = 0.008 + u_energy * 0.012;
    p.x += sin(p.y * 5.2 + t * (2.6 + u_energy * 2.2)) * amp;
    p.y += cos(p.x * 4.4 - t * (2.2 + u_energy * 1.9)) * amp * 0.65;

    // Bulbous cushion body with smooth-max flat pillowy base
    vec2 bodyP = p - vec2(0.0, -0.09);
    float body = length(vec2(bodyP.x * 0.90, bodyP.y * 1.04)) - 0.50;
    body = smax(body, -bodyP.y - 0.43, 0.20);

    // Swaying cute teardrop crown at the top
    float sway = sin(t * (2.0 + u_energy * 2.4)) * (0.045 + u_energy * 0.042);
    vec2 tipA = vec2(0.0, 0.22);
    vec2 tipB = vec2(sway, 0.58);
    float tipSeg = sdSegment(p, tipA, tipB);
    float hTip = clamp((p.y - tipA.y) / (tipB.y - tipA.y), 0.0, 1.0);
    float tipR = mix(0.24, 0.038, smoothstep(0.0, 1.0, hTip));
    float tipP = tipSeg - tipR;

    return smin(body, tipP, 0.22);
}

void main() {
    float minDim = max(min(u_size.x, u_size.y), 1.0);
    vec2 p = (v_uv - 0.5) * (u_size / minDim) * 2.0;

    float d = metapySdf(p);
    float aa = max(fwidth(d), 0.006);
    float mask = 1.0 - smoothstep(-aa, aa, d);
    if (mask <= 0.001) {
        discard;
    }

    // Analytic-style finite-difference normal mapped onto a soft hemisphere dome
    float eps = 0.008;
    vec2 grad = vec2(
        metapySdf(p + vec2(eps, 0.0)) - metapySdf(p - vec2(eps, 0.0)),
        metapySdf(p + vec2(0.0, eps)) - metapySdf(p - vec2(0.0, eps))
    );
    vec2 gNorm = normalize(grad + vec2(1e-5, 0.0));
    float edgeFactor = clamp(-d / 0.48, 0.0, 1.0);
    float domeZ = sqrt(max(0.02, 1.0 - pow(1.0 - edgeFactor, 2.0)));
    vec3 n = normalize(vec3(gNorm * (1.0 - edgeFactor * 0.72), domeZ));
    vec3 v = vec3(0.0, 0.0, 1.0);

    // Liquid-light domain-warped FBM swirls inside the jelly
    vec2 lp = (p - u_offset) * 1.85;
    float tFlow = u_time * (0.38 + u_energy * 0.65);
    float warp = fbm(lp + vec2(tFlow * 0.7, -tFlow * 0.45));
    float swirl = fbm(lp * 1.15 + vec2(warp * 1.4 - tFlow * 0.35, warp * 1.1 + tFlow * 0.28));

    vec3 baseCol = mix(u_c1, u_c2, smoothstep(0.18, 0.82, swirl));
    float vertMix = smoothstep(-0.55, 0.62, p.y - u_offset.y);
    baseCol = mix(baseCol, u_c3, vertMix * 0.56);
    baseCol = mix(baseCol, u_c4, smoothstep(0.32, 0.86, warp) * 0.45);

    // Soft internal bottom caustic light pool
    vec2 causticP = p - u_offset - vec2(0.0, -0.32);
    float causticDist = length(vec2(causticP.x * 0.85, causticP.y * 1.65));
    float causticGlow = smoothstep(0.55, 0.0, causticDist);
    float causticWave = 0.65 + 0.35 * fbm(causticP * 4.5 + vec2(u_time * 0.8, -u_time * 0.4));
    vec3 causticCol = mix(u_c3, vec3(1.0, 0.98, 0.99), 0.55);
    baseCol += causticCol * causticGlow * causticWave * (0.42 + u_energy * 0.16);

    // Subtle subsurface depth darkening near the upper rim contour
    float rimContour = 1.0 - edgeFactor;
    float fresnel = pow(clamp(1.0 - max(dot(n, v), 0.0), 0.0, 1.0), 2.3);
    vec3 rimCol = mix(u_c3, vec3(1.0), 0.52);
    vec3 col = mix(baseCol, baseCol * 0.90 + u_c1 * 0.18, smoothstep(0.0, 0.65, rimContour) * 0.28);
    col += rimCol * fresnel * (0.58 + u_energy * 0.18);

    // Soft locked amber rim shimmer
    if (u_locked > 0.01) {
        vec3 amber = vec3(1.0, 0.78, 0.32);
        col = mix(col, amber, fresnel * 0.48 * u_locked);
    }

    // Crisp dual glossy dewdrop specular highlights (top-left)
    vec3 l1 = normalize(vec3(-0.46, 0.62, 0.64));
    float spec1 = pow(max(dot(n, l1), 0.0), 42.0);
    vec2 dropPos = (p - u_offset - vec2(-0.24, 0.16));
    float angle = 0.55;
    vec2 rotDrop = vec2(
        dropPos.x * cos(angle) - dropPos.y * sin(angle),
        dropPos.x * sin(angle) + dropPos.y * cos(angle)
    );
    float dewMain = smoothstep(0.105, 0.035, length(vec2(rotDrop.x * 1.65, rotDrop.y * 0.85)));
    float dewMini = smoothstep(0.048, 0.016, length(p - u_offset - vec2(-0.14, 0.30)));
    float specTotal = clamp(spec1 * 0.85 + dewMain * 0.82 + dewMini * 0.75, 0.0, 1.0);
    col = mix(col, vec3(1.0, 0.99, 1.0), specTotal * 0.88);

    // Subtle secondary bounce highlight bottom-right
    vec3 l2 = normalize(vec3(0.52, -0.58, 0.63));
    float specBounce = pow(max(dot(n, l2), 0.0), 16.0);
    col += mix(u_c4, vec3(1.0), 0.45) * specBounce * 0.28;

    // Wrong-password rosy distress tint
    if (u_wrong_tint > 0.005) {
        vec3 distress = vec3(1.0, 0.24, 0.38);
        col = mix(col, distress, u_wrong_tint * 0.46);
    }

    // Translucent liquid-jelly alpha (glassy core, lush rim)
    float bodyAlpha = mix(0.76, 0.96, fresnel * 0.7 + rimContour * 0.3);
    float lightLift = mix(1.0, 0.96, u_dark_mode);
    float alpha = mask * bodyAlpha * lightLift;
    col = clamp(col, 0.0, 1.0);

    // Premultiplied alpha output for GL_ONE, GL_ONE_MINUS_SRC_ALPHA
    fragColor = vec4(col * alpha, alpha);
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
    let response = ui.allocate_rect(rect, Sense::click());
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
        let uniforms = phys.uniforms(size_px, state, dark_mode);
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
    dark_mode: bool,
) -> egui::Response {
    let response = ui.allocate_rect(rect, Sense::click());
    if response.clicked() {
        phys.poke();
        phys.spawn_droplets(4, true, mood);
    }

    if !rect.is_positive() {
        return response;
    }

    let painter = ui.painter_at(rect);
    paint_fallback_jelly(&painter, rect, phys, state, dark_mode, true);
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
    let half = rect.width().min(rect.height()) * 0.5;
    let lift = phys.oy.max(0.0);
    let shadow_center = Pos2::new(
        rect.center().x + phys.ox * half,
        rect.center().y + half * 0.56,
    );
    let scale = (1.0 - lift * 0.85).clamp(0.45, 1.05) * phys.sx;
    let rx = half * 0.44 * scale;
    let ry = half * 0.085 * scale;
    let alpha = if dark_mode {
        (85.0 * (1.0 - lift * 0.9)).clamp(20.0, 95.0) as u8
    } else {
        (46.0 * (1.0 - lift * 0.9)).clamp(12.0, 56.0) as u8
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
    let half = rect.width().min(rect.height()) * 0.5;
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

    // Single smooth 48-segment parametric teardrop silhouette (triangle fan mesh).
    let segs: usize = 48;
    let sway = (phys.time_s * (2.0 + phys.energy * 2.4)).sin() * 0.045;
    let center_pos = metapy_to_screen([0.0, -0.08], rect, phys);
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
        let taper = (1.0 - h.powf(1.75) * 0.82).max(0.14);
        let x = c * 0.60 * taper + sway * h.powf(2.0);
        let y = -0.48 + h * 0.98 + h.powf(3.5) * 0.10;
        let pos = metapy_to_screen([x, y], rect, phys);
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

    // Crisp rim stroke so the teardrop reads cleanly like a sticker with zero dark fringe.
    let rim_col = lerp_color(base, Color32::from_rgb(0x3B, 0x1E, 0x2E), 0.22);
    painter.add(Shape::closed_line(
        rim_pts.clone(),
        Stroke::new(1.4_f32, rim_col),
    ));

    // Inner bright belly & caustic glow
    let inner_c = metapy_to_screen([0.0, -0.18], rect, phys);
    let inner_rx = half * 0.38 * phys.sx;
    let inner_ry = half * 0.27 * phys.sy;
    let inner_col = if opaque_colorkey {
        lerp_color(center_col, Color32::WHITE, 0.35)
    } else {
        Color32::from_rgba_unmultiplied(light.r(), light.g(), light.b(), 135)
    };
    painter.add(EllipseShape::filled(
        inner_c,
        Vec2::new(inner_rx, inner_ry),
        inner_col,
    ));

    // Top-left dewdrop specular highlights inside the body
    let spec_c = metapy_to_screen([-0.20, 0.12], rect, phys);
    painter.add(EllipseShape::filled(
        spec_c,
        Vec2::new(half * 0.105 * phys.sx, half * 0.062 * phys.sy),
        Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 210),
    ));
    let mini_c = metapy_to_screen([-0.10, 0.26], rect, phys);
    painter.circle_filled(
        mini_c,
        half * 0.036,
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
    let half = rect.width().min(rect.height()) * 0.5;
    let plum = Color32::from_rgb(0x3B, 0x1E, 0x2E);
    let blush_col = Color32::from_rgba_unmultiplied(0xFF, 0x6B, 0x9B, 118);

    let look_x = phys.eye_x * 0.06;
    let look_y = -phys.eye_y * 0.04;

    let left_eye = metapy_to_screen([-0.19 + look_x, -0.05 + look_y], rect, phys);
    let right_eye = metapy_to_screen([0.19 + look_x, -0.05 + look_y], rect, phys);
    let left_blush = metapy_to_screen([-0.29 + look_x * 0.5, -0.17 + look_y * 0.4], rect, phys);
    let right_blush = metapy_to_screen([0.29 + look_x * 0.5, -0.17 + look_y * 0.4], rect, phys);

    // Rosy cheek blushes
    let blush_r = Vec2::new(half * 0.095, half * 0.052);
    painter.add(EllipseShape::filled(left_blush, blush_r, blush_col));
    painter.add(EllipseShape::filled(right_blush, blush_r, blush_col));

    let eye_stroke = Stroke::new((half * 0.036).clamp(1.8, 4.0), plum);

    if phys.wrong_tint > 0.25 {
        // Flinching `> <` eyes
        paint_chevron_eye(painter, left_eye, half * 0.065, true, eye_stroke);
        paint_chevron_eye(painter, right_eye, half * 0.065, false, eye_stroke);
    } else if state == MetapyVisualState::Done || phys.is_happy() {
        // Joyful `^ ^` curved happy eyes
        paint_happy_arc_eye(painter, left_eye, half * 0.072, eye_stroke);
        paint_happy_arc_eye(painter, right_eye, half * 0.072, eye_stroke);
    } else {
        // Soft dark-plum oval dot eyes with natural blink & crisp white catchlights
        let open = (1.0 - phys.blink).clamp(0.10, 1.0);
        let eye_rx = half * 0.056;
        let eye_ry = half * 0.072 * open;
        painter.add(EllipseShape::filled(
            left_eye,
            Vec2::new(eye_rx, eye_ry),
            plum,
        ));
        painter.add(EllipseShape::filled(
            right_eye,
            Vec2::new(eye_rx, eye_ry),
            plum,
        ));
        if open > 0.45 {
            let catch_r = (half * 0.022).max(1.3);
            let catch_off = Vec2::new(-eye_rx * 0.34, -eye_ry * 0.32);
            let catch_col = Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 240);
            painter.circle_filled(left_eye + catch_off, catch_r, catch_col);
            painter.circle_filled(right_eye + catch_off, catch_r, catch_col);
            let tiny_r = (half * 0.011).max(0.8);
            let tiny_off = Vec2::new(eye_rx * 0.32, eye_ry * 0.34);
            let tiny_col = Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 185);
            painter.circle_filled(left_eye + tiny_off, tiny_r, tiny_col);
            painter.circle_filled(right_eye + tiny_off, tiny_r, tiny_col);
        }
    }

    // Expressive mouth
    let mouth_c = metapy_to_screen([look_x * 0.65, -0.20 + look_y * 0.4], rect, phys);
    let mouth_stroke = Stroke::new((half * 0.028).clamp(1.5, 3.2), plum);
    if phys.wrong_tint > 0.25 {
        // Wobbly `~` mouth
        let w = half * 0.075;
        let h = half * 0.024;
        let pts = vec![
            mouth_c + Vec2::new(-w, h * 0.3),
            mouth_c + Vec2::new(-w * 0.35, -h),
            mouth_c + Vec2::new(w * 0.35, h),
            mouth_c + Vec2::new(w, -h * 0.3),
        ];
        painter.add(Shape::line(pts, mouth_stroke));
    } else if state.is_busy() {
        // Tiny focused `o` mouth
        let r = (half * 0.036).max(2.0);
        painter.circle_filled(mouth_c, r, Color32::from_rgb(0xFF, 0x6E, 0x99));
        painter.circle_stroke(mouth_c, r, mouth_stroke);
    } else if state == MetapyVisualState::Locked {
        // Quiet calm little line mouth
        let w = half * 0.055;
        painter.line_segment(
            [mouth_c + Vec2::new(-w, 0.0), mouth_c + Vec2::new(w, 0.0)],
            mouth_stroke,
        );
    } else {
        // Dainty curved smile
        let segs = 10usize;
        let w = half * 0.072;
        let h = half * 0.038;
        let pts: Vec<Pos2> = (0..=segs)
            .map(|i| {
                let t = i as f32 / segs as f32;
                let x = (t - 0.5) * 2.0 * w;
                let y = (t * std::f32::consts::PI).sin() * h;
                mouth_c + Vec2::new(x, y - h * 0.35)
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

fn lerp_rgb(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn rgb_f32_to_color32(rgb: [f32; 3], alpha: u8) -> Color32 {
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
}
