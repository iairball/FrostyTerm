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
    _pad0: f32,
    bg_color: vec4<f32>,
    accent_color: vec4<f32>,
    gradient_color: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> u: GlassUniforms;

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

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let half_size = u.size_px * 0.5;
    let sharp = u.border_radius <= 0.001;
    let max_r = min(u.border_radius, min(half_size.x, half_size.y));
    let centered = in.px - half_size;

    var outer_mask: f32 = 1.0;
    if !sharp {
        let outer_dist = sd_rounded_box(centered, half_size, max_r);
        outer_mask = 1.0 - smoothstep(-0.75, 0.75, outer_dist);
        if outer_mask <= 0.001 {
            return vec4<f32>(0.0, 0.0, 0.0, 0.0);
        }
    }

    // Frosted glass + accent gradient
    let uv = in.px / max(u.size_px, vec2<f32>(1.0));
    let dir = vec2<f32>(cos(u.gradient_angle_rad), sin(u.gradient_angle_rad));
    let grad_t = clamp(dot(uv - vec2<f32>(0.5), dir) + 0.5, 0.0, 1.0);

    // Subtle secondary glow mixed with accent and gradient target
    let grad_target = mix(u.gradient_color.rgb, u.accent_color.rgb, 0.45);
    var glass_rgb = mix(u.bg_color.rgb, grad_target, grad_t * u.gradient_intensity);

    // Subtle frosted specular sheen near top & diagonal corner
    let sheen = exp(-uv.y * 6.0) * 0.055 + pow(1.0 - grad_t, 3.0) * 0.025;
    glass_rgb = clamp(glass_rgb + vec3<f32>(sheen), vec3<f32>(0.0), vec3<f32>(1.0));

    // Toggleable frosted glass micro-grain shader
    if u.grain_amount > 0.0001 {
        let n1 = hash12(floor(in.px) + vec2<f32>(17.0, 53.0));
        let n2 = hash12(floor(in.px * 0.5) + vec2<f32>(91.0, 13.0));
        let grain = ((n1 * 0.7 + n2 * 0.3) - 0.5) * u.grain_amount;
        glass_rgb = clamp(glass_rgb + vec3<f32>(grain), vec3<f32>(0.0), vec3<f32>(1.0));
    }

    // Inset outline following the Accent Color
    var out_rgb = glass_rgb;
    var out_alpha = u.opacity;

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
