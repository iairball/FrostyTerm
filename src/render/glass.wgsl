struct GlassUniforms {
    size_px: vec2<f32>,
    border_radius: f32,
    inset_offset: f32,
    inset_thickness: f32,
    opacity: f32,
    grain_amount: f32,
    gradient_angle_rad: f32,
    gradient_intensity: f32,
    inset_alpha: f32,
    time_secs: f32,
    blur_refraction_enabled: f32,
    blur_strength: f32,
    refraction_strength: f32,
    has_backdrop_tex: f32,
    _pad1: f32,
    bg_color: vec4<f32>,
    accent_color: vec4<f32>,
    gradient_color: vec4<f32>,
    backdrop_uv_rect: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> u: GlassUniforms;
@group(0) @binding(1)
var backdrop_sampler: sampler;
@group(0) @binding(2)
var backdrop_tex: texture_2d<f32>;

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
    out.px = uv * u.size_px;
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

fn sample_backdrop_clamped(uv: vec2<f32>) -> vec3<f32> {
    let atlas_uv = u.backdrop_uv_rect.xy + uv * u.backdrop_uv_rect.zw;
    let clamped = clamp(atlas_uv, vec2<f32>(0.001), vec2<f32>(0.999));
    return textureSampleLevel(backdrop_tex, backdrop_sampler, clamped, 0.0).rgb;
}

fn sample_blurred_refract_backdrop(
    uv: vec2<f32>,
    edge_px: f32,
    edge_dir: vec2<f32>,
) -> vec3<f32> {
    let bevel = exp(-edge_px / 34.0);
    let inner_lens = (1.0 - bevel) * 0.008;
    let refract_uv = uv - edge_dir * (bevel * 0.052 + inner_lens) * u.refraction_strength;
    let disp = edge_dir * bevel * u.refraction_strength * 0.0075;

    let radius_px = u.blur_strength * 28.0;
    let texel = radius_px / max(u.size_px, vec2<f32>(1.0));

    let r1 = texel * 0.5;
    let r2 = texel;
    let o1 = vec2<f32>(1.0, 0.0);
    let o2 = vec2<f32>(0.0, 1.0);
    let o3 = vec2<f32>(0.707, 0.707);
    let o4 = vec2<f32>(-0.707, 0.707);

    let c_g = (
        sample_backdrop_clamped(refract_uv) * 2.0 +
        sample_backdrop_clamped(refract_uv + o1 * r1) * 1.4 +
        sample_backdrop_clamped(refract_uv - o1 * r1) * 1.4 +
        sample_backdrop_clamped(refract_uv + o2 * r1) * 1.4 +
        sample_backdrop_clamped(refract_uv - o2 * r1) * 1.4 +
        sample_backdrop_clamped(refract_uv + o3 * r1) * 1.2 +
        sample_backdrop_clamped(refract_uv - o3 * r1) * 1.2 +
        sample_backdrop_clamped(refract_uv + o4 * r1) * 1.2 +
        sample_backdrop_clamped(refract_uv - o4 * r1) * 1.2 +
        sample_backdrop_clamped(refract_uv + o1 * r2) * 0.8 +
        sample_backdrop_clamped(refract_uv - o1 * r2) * 0.8 +
        sample_backdrop_clamped(refract_uv + o2 * r2) * 0.8 +
        sample_backdrop_clamped(refract_uv - o2 * r2) * 0.8 +
        sample_backdrop_clamped(refract_uv + o3 * r2) * 0.7 +
        sample_backdrop_clamped(refract_uv - o3 * r2) * 0.7 +
        sample_backdrop_clamped(refract_uv + o4 * r2) * 0.7 +
        sample_backdrop_clamped(refract_uv - o4 * r2) * 0.7
    ) / 18.4;

    let c_r = (
        sample_backdrop_clamped(refract_uv + disp) * 2.0 +
        sample_backdrop_clamped(refract_uv + disp + o1 * r1) +
        sample_backdrop_clamped(refract_uv + disp - o1 * r1) +
        sample_backdrop_clamped(refract_uv + disp + o2 * r1) +
        sample_backdrop_clamped(refract_uv + disp - o2 * r1) +
        sample_backdrop_clamped(refract_uv + disp + o3 * r2) +
        sample_backdrop_clamped(refract_uv + disp - o3 * r2)
    ) / 8.0;

    let c_b = (
        sample_backdrop_clamped(refract_uv - disp) * 2.0 +
        sample_backdrop_clamped(refract_uv - disp + o1 * r1) +
        sample_backdrop_clamped(refract_uv - disp - o1 * r1) +
        sample_backdrop_clamped(refract_uv - disp + o2 * r1) +
        sample_backdrop_clamped(refract_uv - disp - o2 * r1) +
        sample_backdrop_clamped(refract_uv - disp + o4 * r2) +
        sample_backdrop_clamped(refract_uv - disp - o4 * r2)
    ) / 8.0;

    let disp_blend = clamp(u.refraction_strength * 1.4, 0.0, 1.0);
    return vec3<f32>(
        mix(c_g.r, c_r.r, disp_blend),
        c_g.g,
        mix(c_g.b, c_b.b, disp_blend),
    );
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let half_size = u.size_px * 0.5;
    let sharp = u.border_radius <= 0.001;
    let max_r = min(u.border_radius, min(half_size.x, half_size.y));
    let centered = in.px - half_size;
    let box_dist = sd_rounded_box(centered, half_size, select(max_r, 0.0, sharp));

    var outer_mask: f32 = 1.0;
    if !sharp {
        outer_mask = 1.0 - smoothstep(-0.75, 0.75, box_dist);
        if outer_mask <= 0.001 {
            return vec4<f32>(0.0, 0.0, 0.0, 0.0);
        }
    }

    // Frosted glass + accent gradient
    let uv = in.px / max(u.size_px, vec2<f32>(1.0));
    let dir = vec2<f32>(cos(u.gradient_angle_rad), sin(u.gradient_angle_rad));
    let grad_t = clamp(dot(uv - vec2<f32>(0.5), dir) + 0.5, 0.0, 1.0);

    let grad_target = mix(u.gradient_color.rgb, u.accent_color.rgb, 0.45);
    var glass_rgb = mix(u.bg_color.rgb, grad_target, grad_t * u.gradient_intensity);

    let sheen = exp(-uv.y * 6.0) * 0.055 + pow(1.0 - grad_t, 3.0) * 0.025;
    glass_rgb = clamp(glass_rgb + vec3<f32>(sheen), vec3<f32>(0.0), vec3<f32>(1.0));

    if u.grain_amount > 0.0001 {
        let n1 = hash12(floor(in.px) + vec2<f32>(17.0, 53.0));
        let n2 = hash12(floor(in.px * 0.5) + vec2<f32>(91.0, 13.0));
        let grain = ((n1 * 0.7 + n2 * 0.3) - 0.5) * u.grain_amount;
        glass_rgb = clamp(glass_rgb + vec3<f32>(grain), vec3<f32>(0.0), vec3<f32>(1.0));
    }

    var out_rgb = glass_rgb;
    var out_alpha = u.opacity;

    // Opt-in multi-tap backdrop blur + edge bevel lens refraction + subtle Fresnel highlight
    if u.blur_refraction_enabled > 0.5 {
        let edge_px = max(-box_dist, 0.0);
        let dir_len = length(centered);
        let edge_dir = select(vec2<f32>(0.0, -1.0), centered / dir_len, dir_len > 0.001);

        if u.has_backdrop_tex > 0.5 {
            let bg_blur = sample_blurred_refract_backdrop(uv, edge_px, edge_dir);
            let tint_mix = select(clamp(u.opacity * 0.66, 0.12, 0.82), 1.0, u.opacity >= 0.99);
            out_rgb = mix(bg_blur, out_rgb, tint_mix);
            out_alpha = 1.0;
        }

        let fresnel = pow(clamp(1.0 - edge_px / 18.0, 0.0, 1.0), 2.5) * u.refraction_strength;
        let bevel_band = exp(-pow((edge_px - 2.5) / 3.0, 2.0)) * u.refraction_strength;
        let angle_light = clamp(
            0.5 + 0.5 * dot(edge_dir, normalize(vec2<f32>(-0.7, -0.7))),
            0.2,
            1.0,
        );
        let rim_tint = mix(vec3<f32>(1.0), u.accent_color.rgb, 0.35);
        let chroma_rim = vec3<f32>(
            0.012 * max(edge_dir.x, 0.0),
            0.006,
            0.014 * max(-edge_dir.x, 0.0),
        ) * bevel_band;
        let highlight = rim_tint * (fresnel * 0.045 * angle_light + bevel_band * 0.025) + chroma_rim;
        out_rgb = clamp(out_rgb + highlight, vec3<f32>(0.0), vec3<f32>(1.0));
    }

    // Inset outline following the Accent Color
    if u.inset_thickness > 0.05 && u.inset_alpha > 0.005 {
        let inset_half = max(half_size - vec2<f32>(u.inset_offset), vec2<f32>(2.0));
        let inset_r = select(max(max_r - u.inset_offset, 2.0), 0.0, sharp);
        let inset_dist = sd_rounded_box(centered, inset_half, inset_r);
        let half_t = u.inset_thickness * 0.5;
        let ring = 1.0 - smoothstep(half_t - 0.7, half_t + 0.7, abs(inset_dist));
        let ring_strength = ring * u.inset_alpha;
        out_rgb = mix(out_rgb, u.accent_color.rgb, ring_strength);
        out_alpha = max(out_alpha, ring_strength * 0.92);
    }

    let final_alpha = clamp(out_alpha * outer_mask, 0.0, 1.0);
    return vec4<f32>(out_rgb * final_alpha, final_alpha);
}
