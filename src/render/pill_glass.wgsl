struct PillGlassUniforms {
    pill_rect_px: vec4<f32>,
    bg_color: vec4<f32>,
    accent_color: vec4<f32>,
    gradient_color: vec4<f32>,
    surface_size_px: vec2<f32>,
    border_radius_px: f32,
    opacity: f32,
    blur_strength: f32,
    refraction_strength: f32,
    grain_amount: f32,
    is_light: f32,
};

@group(0) @binding(0)
var<uniform> u: PillGlassUniforms;
@group(0) @binding(1)
var scene_sampler: sampler;
@group(0) @binding(2)
var scene_tex: texture_2d<f32>;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) px: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    let ndc = positions[idx];
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    var out: VsOut;
    out.pos = vec4<f32>(ndc, 0.0, 1.0);
    out.px = uv * u.surface_size_px;
    return out;
}

fn sd_rounded_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + vec2<f32>(r);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn hash12(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.xyx) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

fn sample_scene(uv: vec2<f32>) -> vec4<f32> {
    let clamped = clamp(uv, vec2<f32>(0.0005), vec2<f32>(0.9995));
    return textureSampleLevel(scene_tex, scene_sampler, clamped, 0.0);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let pill_origin = u.pill_rect_px.xy;
    let pill_size = max(u.pill_rect_px.zw, vec2<f32>(1.0));
    let half_size = pill_size * 0.5;
    let centered = in.px - (pill_origin + half_size);
    let max_r = min(u.border_radius_px, min(half_size.x, half_size.y));
    let dist = sd_rounded_box(centered, half_size, max_r);

    let mask = 1.0 - smoothstep(-0.75, 0.75, dist);
    if mask <= 0.001 {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }

    let edge_px = max(-dist, 0.0);

    // Analytical outward normal of rounded box for smooth lens & bevel refraction
    let q = abs(centered) - half_size + vec2<f32>(max_r);
    let s = sign(centered);
    var edge_dir: vec2<f32>;
    if q.x > 0.0 && q.y > 0.0 {
        edge_dir = normalize(q) * s;
    } else if q.x > q.y {
        edge_dir = vec2<f32>(s.x, 0.0);
    } else {
        edge_dir = vec2<f32>(0.0, s.y);
    }

    let bevel = exp(-edge_px / 11.0);
    let refract_px = in.px - edge_dir * (bevel * 11.0 + (1.0 - bevel) * 2.2) * u.refraction_strength;
    let inv_surf = 1.0 / max(u.surface_size_px, vec2<f32>(1.0));
    let refract_uv = refract_px * inv_surf;
    let disp_uv = edge_dir * (bevel * 2.2 * u.refraction_strength) * inv_surf;

    // Multi-tap blur of the window and terminal text underneath
    let radius_px = u.blur_strength * 14.0;
    let r1 = radius_px * 0.45 * inv_surf;
    let r2 = radius_px * inv_surf;

    let o1 = vec2<f32>(1.0, 0.0);
    let o2 = vec2<f32>(0.0, 1.0);
    let o3 = vec2<f32>(0.707, 0.707);
    let o4 = vec2<f32>(-0.707, 0.707);

    let c_center = (
        sample_scene(refract_uv) * 2.0 +
        sample_scene(refract_uv + o1 * r1) * 1.4 +
        sample_scene(refract_uv - o1 * r1) * 1.4 +
        sample_scene(refract_uv + o2 * r1) * 1.4 +
        sample_scene(refract_uv - o2 * r1) * 1.4 +
        sample_scene(refract_uv + o3 * r1) * 1.1 +
        sample_scene(refract_uv - o3 * r1) * 1.1 +
        sample_scene(refract_uv + o4 * r1) * 1.1 +
        sample_scene(refract_uv - o4 * r1) * 1.1 +
        sample_scene(refract_uv + o1 * r2) * 0.7 +
        sample_scene(refract_uv - o1 * r2) * 0.7 +
        sample_scene(refract_uv + o2 * r2) * 0.7 +
        sample_scene(refract_uv - o2 * r2) * 0.7
    ) / 14.8;

    let disp_blend = clamp(u.refraction_strength * 0.85, 0.0, 1.0);
    let c_r = sample_scene(refract_uv + disp_uv);
    let c_b = sample_scene(refract_uv - disp_uv);
    let scene_premul = vec4<f32>(
        mix(c_center.r, c_r.r, disp_blend),
        c_center.g,
        mix(c_center.b, c_b.b, disp_blend),
        c_center.a,
    );
    let scene_rgb = scene_premul.rgb / max(scene_premul.a, 0.001);

    // Frosted pill glass tint matching theme colors
    let local_uv = clamp((in.px - pill_origin) / pill_size, vec2<f32>(0.0), vec2<f32>(1.0));
    let grad_target = mix(u.gradient_color.rgb, u.accent_color.rgb, 0.35);
    var tint_rgb = mix(u.bg_color.rgb, grad_target, local_uv.x * 0.25);

    let sheen = exp(-local_uv.y * 4.5) * 0.06;
    tint_rgb = clamp(tint_rgb + vec3<f32>(sheen), vec3<f32>(0.0), vec3<f32>(1.0));

    if u.grain_amount > 0.0001 {
        let n1 = hash12(floor(in.px) + vec2<f32>(17.0, 53.0));
        let grain = (n1 - 0.5) * u.grain_amount;
        tint_rgb = clamp(tint_rgb + vec3<f32>(grain), vec3<f32>(0.0), vec3<f32>(1.0));
    }

    let tint_mix = clamp(u.opacity * 0.36, 0.04, 0.80);
    var out_rgb = mix(scene_rgb, tint_rgb, tint_mix);
    let out_a = clamp(max(scene_premul.a, u.opacity * 0.85), 0.0, 1.0);

    // Subtle glass Fresnel rim & crisp rounded pill border
    let fresnel = pow(clamp(1.0 - edge_px / 10.0, 0.0, 1.0), 2.4) * u.refraction_strength;
    let angle_light = clamp(0.5 + 0.5 * dot(edge_dir, normalize(vec2<f32>(-0.6, -0.8))), 0.25, 1.0);
    let rim_tint = mix(vec3<f32>(1.0), u.accent_color.rgb, 0.35);
    out_rgb = clamp(out_rgb + rim_tint * (fresnel * 0.09 * angle_light), vec3<f32>(0.0), vec3<f32>(1.0));

    let border_band = 1.0 - smoothstep(0.4, 1.6, edge_px);
    let border_rgb = select(
        mix(vec3<f32>(1.0), u.accent_color.rgb, 0.32),
        mix(vec3<f32>(0.18), u.accent_color.rgb, 0.45),
        u.is_light > 0.5,
    );
    let border_alpha = select(0.28, 0.22, u.is_light > 0.5) * border_band;
    out_rgb = mix(out_rgb, border_rgb, border_alpha);

    return vec4<f32>(out_rgb * mask, out_a * mask);
}
