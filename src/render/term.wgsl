struct FrameUniforms {
    size_px: vec2<f32>,
    border_radius: f32,
    clip_inset: f32,
};

@group(0) @binding(0)
var<uniform> frame: FrameUniforms;

@group(1) @binding(0)
var tex_sampler: sampler;

@group(1) @binding(1)
var tex_data: texture_2d<f32>;

struct VsInput {
    @location(0) rect: vec4<f32>,
    @location(1) uv: vec4<f32>,
    @location(2) color: vec4<f32>,
    @location(3) mode: u32,
};

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) px: vec2<f32>,
    @location(3) @interpolate(flat) mode: u32,
};

@vertex
fn vs_main(@builtin(vertex_index) v_idx: u32, inst: VsInput) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 1.0),
    );
    let c = corners[v_idx];
    let px = inst.rect.xy + c * inst.rect.zw;
    let ndc = vec2<f32>(
        (px.x / frame.size_px.x) * 2.0 - 1.0,
        1.0 - (px.y / frame.size_px.y) * 2.0,
    );
    var out: VsOut;
    out.pos = vec4<f32>(ndc, 0.0, 1.0);
    out.uv = mix(inst.uv.xy, inst.uv.zw, c);
    out.color = inst.color;
    out.px = px;
    out.mode = inst.mode;
    return out;
}

fn sd_rounded_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + vec2<f32>(r);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let s = textureSampleLevel(tex_data, tex_sampler, in.uv, 0.0);
    let half_size = frame.size_px * 0.5;
    let clip_half = max(half_size - vec2<f32>(frame.clip_inset), vec2<f32>(1.0));
    let clip_r = select(
        max(min(frame.border_radius, min(half_size.x, half_size.y)) - frame.clip_inset, 1.0),
        0.0,
        frame.border_radius <= 0.001,
    );
    let dist = sd_rounded_box(in.px - half_size, clip_half, clip_r);
    let clip_mask = 1.0 - smoothstep(-0.75, 0.75, dist);
    if clip_mask <= 0.001 {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }

    var rgba: vec4<f32>;
    if in.mode == 0u {
        // Solid rectangle (premultiply straight alpha)
        rgba = vec4<f32>(in.color.rgb * in.color.a, in.color.a);
    } else if in.mode == 1u {
        // Grayscale / alpha glyph mask stored in texture alpha (with subtle stem crispness for gamma-space target)
        let a = pow(s.a, 0.82) * in.color.a;
        rgba = vec4<f32>(in.color.rgb * a, a);
    } else if in.mode == 2u {
        // RGBA image or color emoji (straight alpha -> premultiplied)
        let a = s.a * in.color.a;
        rgba = vec4<f32>(s.rgb * in.color.rgb * a, a);
    } else {
        // Premultiplied RGBA image (e.g. Frosty logo): texels already premultiplied during resize
        rgba = vec4<f32>(s.rgb * in.color.rgb, s.a) * in.color.a;
    }

    return rgba * clip_mask;
}
