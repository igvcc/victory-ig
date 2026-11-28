//! Clean-room D3D12 compute upscaler (Edge-Directed Lanczos-2) and
//! post-upscale Contrast-Adaptive Sharpening (CAS) + local clarity pass.
//!
//! Buffer placement and transfers (`AGENTS.md`):
//! 1. **Lanczos-2 upscaler (`upscale_compute`)**: reads the title's host
//!    colour texture (`ID3D12Resource`, `D3D12_HEAP_TYPE_DEFAULT` on card)
//!    via SRV and writes the title's host output texture
//!    (`D3D12_HEAP_TYPE_DEFAULT` on card) via UAV inside the title's command
//!    list. Zero CPU staging, zero readback, zero extra VRAM hops.
//! 2. **Post CAS + clarity (`apply_post`)**: runs right before `Panel` and
//!    `Menu` draw onto the swap chain back buffer. When `VICTORY_SHARPEN` and
//!    `VICTORY_CLARITY` are both 0 (the default), it returns immediately with
//!    no barriers, copies, or allocations. When enabled, DXGI swap chain
//!    buffers (`DXGI_USAGE_RENDER_TARGET_OUTPUT`) do not carry SRV flags, so
//!    `apply_post` copies the back buffer once into a single on-card
//!    `D3D12_HEAP_TYPE_DEFAULT` `scratch_in` texture (`COPY_SOURCE` back ->
//!    `scratch_in` SRV) and draws a fullscreen pixel shader directly into the
//!    back buffer RTV (`RENDER_TARGET` -> `target_state`). All bytes stay on
//!    the card with zero PCIe bus traffic.
//!
//! Switches (read once on first use, updatable live via [`sync_env`]):
//! - `VICTORY_UPSCALER`: `auto` | `dlss` | `lanczos` | `off` (unset leaves
//!   existing behavior untouched: `VICTORY_DLSS=1` controls DLSS, otherwise
//!   the title's own FidelityFX runs).
//! - `VICTORY_SHARPEN`: `0.0..=1.0` (default `0.0`).
//! - `VICTORY_CLARITY`: `0.0..=1.0` (default `0.0`).

use std::sync::Once;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// Selected upscaler policy from `VICTORY_UPSCALER`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Mode {
    /// Environment variable unset or empty: keep original behavior untouched.
    Unset = 0,
    /// Prefer DLSS when available, otherwise fall back to Edge-Directed Lanczos-2.
    Auto = 1,
    /// Prefer Streamline DLSS (same dispatch behavior as `Unset`).
    Dlss = 2,
    /// Route FidelityFX upscale dispatches through our D3D12 compute Lanczos-2.
    Lanczos = 3,
    /// Explicitly disable our upscaler override.
    Off = 4,
}

impl Mode {
    pub fn from_name(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Self::Auto,
            "dlss" => Self::Dlss,
            "lanczos" | "lanczos2" | "lanczos-2" => Self::Lanczos,
            "off" | "0" | "none" => Self::Off,
            _ => Self::Unset,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Unset => "unset",
            Self::Auto => "auto",
            Self::Dlss => "dlss",
            Self::Lanczos => "lanczos",
            Self::Off => "off",
        }
    }

    fn from_u32(v: u32) -> Self {
        match v {
            1 => Self::Auto,
            2 => Self::Dlss,
            3 => Self::Lanczos,
            4 => Self::Off,
            _ => Self::Unset,
        }
    }
}

struct LiveConfig {
    init: Once,
    mode: AtomicU32,
    sharpen: AtomicU32,
    clarity: AtomicU32,
}

static LIVE: LiveConfig = LiveConfig {
    init: Once::new(),
    mode: AtomicU32::new(Mode::Unset as u32),
    sharpen: AtomicU32::new(0),
    clarity: AtomicU32::new(0),
};

fn parse_unit_float(raw: &str) -> f32 {
    raw.trim()
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
        .map_or(0.0, |v| v.clamp(0.0, 1.0))
}

fn read_env_into_live() {
    let mode = std::env::var("VICTORY_UPSCALER")
        .ok()
        .map_or(Mode::Unset, |v| Mode::from_name(&v));
    let sharpen = std::env::var("VICTORY_SHARPEN")
        .ok()
        .map_or(0.0, |v| parse_unit_float(&v));
    let clarity = std::env::var("VICTORY_CLARITY")
        .ok()
        .map_or(0.0, |v| parse_unit_float(&v));
    LIVE.mode.store(mode as u32, Relaxed);
    LIVE.sharpen.store(sharpen.to_bits(), Relaxed);
    LIVE.clarity.store(clarity.to_bits(), Relaxed);
}

fn ensure_init() {
    LIVE.init.call_once(read_env_into_live);
}

/// Re-reads `VICTORY_UPSCALER`, `VICTORY_SHARPEN`, and `VICTORY_CLARITY` so
/// F1 menu edits take effect immediately.
pub(crate) fn sync_env() {
    ensure_init();
    read_env_into_live();
}

/// Current live `VICTORY_UPSCALER` mode.
pub fn mode() -> Mode {
    ensure_init();
    Mode::from_u32(LIVE.mode.load(Relaxed))
}

/// Current live `VICTORY_SHARPEN` strength (`0.0..=1.0`).
pub fn sharpen() -> f32 {
    ensure_init();
    f32::from_bits(LIVE.sharpen.load(Relaxed))
}

/// Current live `VICTORY_CLARITY` strength (`0.0..=1.0`).
pub fn clarity() -> f32 {
    ensure_init();
    f32::from_bits(LIVE.clarity.load(Relaxed))
}

/// Whether `victory-hle` should interpose `amd_fidelityfx_loader_xbox.dll` for
/// our upscaler policy even when Streamline DLSS/FG is off.
///
/// False when `VICTORY_UPSCALER` is unset or `off`/`dlss`, keeping behavior
/// untouched unless opted in.
pub fn interposing() -> bool {
    matches!(mode(), Mode::Auto | Mode::Lanczos)
}

/// Whether Edge-Directed Lanczos-2 compute upscaling is currently active.
pub fn is_lanczos_active() -> bool {
    match mode() {
        Mode::Lanczos => true,
        Mode::Auto => {
            #[cfg(windows)]
            {
                !crate::streamline::upscaling()
            }
            #[cfg(not(windows))]
            {
                true
            }
        }
        Mode::Unset | Mode::Dlss | Mode::Off => false,
    }
}

#[cfg(windows)]
mod win {
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
    use std::sync::{Mutex, OnceLock};

    use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
    use windows::Win32::Graphics::Direct3D::ID3DBlob;
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::*;
    use windows::core::{PCSTR, s};

    use crate::host::Host;
    use crate::streamline::{COLOUR, OUTPUT, Upscale};

    /// Ring slots for `upscale_compute` descriptors so overlapping frames do not
    /// overwrite descriptor table slots still in flight on the GPU.
    const UPSCALE_RING_SLOTS: usize = 64;

    /// Scratch/descriptor ring size for `apply_post` (swap chain uses 2 buffers,
    /// so 4 slots guarantees no in-flight back-buffer race).
    const POST_RING_SLOTS: usize = 4;

    const COLOR_SDR: u32 = 0;
    const COLOR_PQ: u32 = 1;
    const COLOR_SCRGB: u32 = 2;

    pub(super) const UPSCALE_HLSL: &str = r#"
#define UPSCALE_RS "RootConstants(b0, num32BitConstants=6), DescriptorTable(SRV(t0, numDescriptors=1), UAV(u0, numDescriptors=1)), StaticSampler(s0, filter=FILTER_MIN_MAG_MIP_LINEAR, addressU=TEXTURE_ADDRESS_CLAMP, addressV=TEXTURE_ADDRESS_CLAMP)"

cbuffer UpscaleParams : register(b0) {
    uint src_w;
    uint src_h;
    uint dst_w;
    uint dst_h;
    uint color_mode;
    float reserve_pad;
};

Texture2D<float4> src : register(t0);
RWTexture2D<float4> dst : register(u0);
SamplerState samp_lin : register(s0);

static const float PI = 3.14159265;

float4 sanitize(float4 c) {
    return isnan(c) ? float4(0, 0, 0, 1) : c;
}

float perceptual_luma(float3 c) {
    if (color_mode == 2) {
        float y = dot(max(c, 0.0), float3(0.2126, 0.7152, 0.0722));
        return y / (1.0 + y);
    }
    if (color_mode == 1) {
        return dot(saturate(c), float3(0.2627, 0.6780, 0.0593));
    }
    return dot(saturate(c), float3(0.2126, 0.7152, 0.0722));
}

float lanczos2(float x) {
    float ax = abs(x);
    if (ax < 1e-4) {
        return 1.0;
    }
    if (ax >= 2.0) {
        return 0.0;
    }
    float px = PI * ax;
    float px2 = 0.5 * px;
    return (sin(px) / px) * (sin(px2) / px2);
}

float4 load_clamped(int2 p, int2 max_coord) {
    int2 cp = clamp(p, int2(0, 0), max_coord);
    return sanitize(src.Load(int3(cp, 0)));
}

[RootSignature(UPSCALE_RS)]
[numthreads(8, 8, 1)]
void upscale_main(uint3 tid : SV_DispatchThreadID) {
    if (tid.x >= dst_w || tid.y >= dst_h) {
        return;
    }
    float2 src_size = float2(src_w, src_h);
    float2 dst_size = float2(dst_w, dst_h);
    float2 ratio = src_size / dst_size;
    float2 uv_center = (float2(tid.xy) + 0.5) / dst_size;

    // Downsample (ratio > 1): crisp 4-tap area box over the source pixel footprint.
    if (ratio.x > 1.0 || ratio.y > 1.0) {
        float2 step_uv = 0.25 * ratio / src_size;
        float4 c0 = sanitize(src.SampleLevel(samp_lin, uv_center + float2(-step_uv.x, -step_uv.y), 0));
        float4 c1 = sanitize(src.SampleLevel(samp_lin, uv_center + float2( step_uv.x, -step_uv.y), 0));
        float4 c2 = sanitize(src.SampleLevel(samp_lin, uv_center + float2(-step_uv.x,  step_uv.y), 0));
        float4 c3 = sanitize(src.SampleLevel(samp_lin, uv_center + float2( step_uv.x,  step_uv.y), 0));
        float4 out_col = 0.25 * (c0 + c1 + c2 + c3);
        out_col.rgb = (color_mode == 2) ? max(out_col.rgb, 0.0) : saturate(out_col.rgb);
        out_col.a = saturate(out_col.a);
        dst[tid.xy] = out_col;
        return;
    }

    float2 src_pos = uv_center * src_size - 0.5;
    int2 base = int2(floor(src_pos));
    float2 frac = src_pos - float2(base);
    int2 max_coord = int2(src_w - 1, src_h - 1);

    float4 taps[16];
    float lum[16];
    [unroll]
    for (int iy = -1; iy <= 2; ++iy) {
        [unroll]
        for (int ix = -1; ix <= 2; ++ix) {
            int idx = (iy + 1) * 4 + (ix + 1);
            float4 c = load_clamped(base + int2(ix, iy), max_coord);
            taps[idx] = c;
            lum[idx] = perceptual_luma(c.rgb);
        }
    }

    // 2x2 central neighborhood bounds for deringing.
    float4 c00 = taps[5];
    float4 c10 = taps[6];
    float4 c01 = taps[9];
    float4 c11 = taps[10];
    float3 c_min = min(min(c00.rgb, c10.rgb), min(c01.rgb, c11.rgb));
    float3 c_max = max(max(c00.rgb, c10.rgb), max(c01.rgb, c11.rgb));

    // Structure tensor over the 2x2 central texels using the loaded 4x4 tile.
    float jxx = 0.0;
    float jyy = 0.0;
    float jxy = 0.0;
    [unroll]
    for (int cy = 1; cy <= 2; ++cy) {
        [unroll]
        for (int cx = 1; cx <= 2; ++cx) {
            float dx = 0.5 * (lum[cy * 4 + (cx + 1)] - lum[cy * 4 + (cx - 1)]);
            float dy = 0.5 * (lum[(cy + 1) * 4 + cx] - lum[(cy - 1) * 4 + cx]);
            jxx += dx * dx;
            jyy += dy * dy;
            jxy += dx * dy;
        }
    }

    float trace = jxx + jyy;
    float diff = jxx - jyy;
    float disc = sqrt(max(0.0, diff * diff + 4.0 * jxy * jxy));
    float lam1 = 0.5 * (trace + disc);
    float lam2 = 0.5 * (trace - disc);
    float raw_coh = (lam1 - lam2) / max(lam1 + lam2 + 1e-5, 1e-5);
    float contrast_gate = trace / (trace + 0.002);
    float coh = saturate(raw_coh * contrast_gate);

    float2 grad = float2(1.0, 0.0);
    if (disc > 1e-6) {
        float2 v = (abs(jxy) > 1e-7 || jxx >= jyy)
            ? float2(lam1 - jyy, jxy)
            : float2(jxy, lam1 - jxx);
        float len2 = dot(v, v);
        if (len2 > 1e-12) {
            grad = v * rsqrt(len2);
        }
    }
    float2 tang = float2(-grad.y, grad.x);

    // Edge-directed anisotropic Lanczos-2 kernel: widens along the edge tangent
    // and tightens across the gradient while keeping nearest taps inside the
    // positive main lobe (max across_scale = 1.35).
    float along_scale = 1.0 - 0.35 * coh;
    float across_scale = 1.0 + 0.35 * coh;

    float3 acc = float3(0.0, 0.0, 0.0);
    float w_sum = 0.0;
    [unroll]
    for (int ky = -1; ky <= 2; ++ky) {
        [unroll]
        for (int kx = -1; kx <= 2; ++kx) {
            int idx = (ky + 1) * 4 + (kx + 1);
            float2 d = float2(kx, ky) - frac;
            float w_iso = lanczos2(d.x) * lanczos2(d.y);
            float d_along = dot(d, tang) * along_scale;
            float d_across = dot(d, grad) * across_scale;
            float w_dir = lanczos2(d_along) * lanczos2(d_across);
            float w = lerp(w_iso, w_dir, coh);
            acc += taps[idx].rgb * w;
            w_sum += w;
        }
    }

    float4 bilin = lerp(lerp(c00, c10, frac.x), lerp(c01, c11, frac.x), frac.y);
    float3 rgb = (w_sum > 1e-4) ? (acc / w_sum) : bilin.rgb;
    rgb = clamp(rgb, c_min, c_max);
    rgb = (color_mode == 2) ? max(rgb, 0.0) : saturate(rgb);

    dst[tid.xy] = float4(rgb, saturate(bilin.a));
}
"#;

    pub(super) const POST_HLSL: &str = r#"
#define POST_RS "RootConstants(b0, num32BitConstants=5), DescriptorTable(SRV(t0, numDescriptors=1), visibility=SHADER_VISIBILITY_PIXEL), StaticSampler(s0, filter=FILTER_MIN_MAG_MIP_LINEAR, addressU=TEXTURE_ADDRESS_CLAMP, addressV=TEXTURE_ADDRESS_CLAMP, visibility=SHADER_VISIBILITY_PIXEL)"

cbuffer PostParams : register(b0) {
    uint width;
    uint height;
    uint color_mode;
    float sharpen;
    float clarity;
};

Texture2D<float4> src : register(t0);
SamplerState samp_lin : register(s0);

struct PostVSOut {
    float4 pos : SV_Position;
    float2 uv  : TEXCOORD0;
};

[RootSignature(POST_RS)]
PostVSOut post_vs(uint id : SV_VertexID) {
    PostVSOut o;
    o.uv = float2((id << 1) & 2, id & 2);
    o.pos = float4(o.uv * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
    return o;
}

float4 sanitize(float4 c) {
    return isnan(c) ? float4(0, 0, 0, 1) : c;
}

float3 to_work(float3 c) {
    if (color_mode == 2) {
        float3 p = max(c, 0.0);
        return p / (1.0 + p);
    }
    return saturate(c);
}

float3 from_work(float3 w) {
    if (color_mode == 2) {
        float3 p = clamp(w, 0.0, 0.9999);
        return p / max(1.0 - p, 1e-4);
    }
    return saturate(w);
}

float work_luma(float3 w) {
    if (color_mode == 1) {
        return dot(w, float3(0.2627, 0.6780, 0.0593));
    }
    return dot(w, float3(0.2126, 0.7152, 0.0722));
}

float3 load_work(int2 p, int2 max_coord) {
    int2 cp = clamp(p, int2(0, 0), max_coord);
    return to_work(sanitize(src.Load(int3(cp, 0))).rgb);
}

[RootSignature(POST_RS)]
float4 post_ps(PostVSOut v) : SV_Target {
    int2 coord = int2(v.pos.xy);
    int2 max_coord = int2(width - 1, height - 1);

    float4 center_raw = sanitize(src.Load(int3(coord, 0)));
    float3 c_c = to_work(center_raw.rgb);
    float3 col = c_c;

    float sh = saturate(sharpen);
    if (sh > 0.0) {
        float3 c_tl = load_work(coord + int2(-1, -1), max_coord);
        float3 c_t  = load_work(coord + int2( 0, -1), max_coord);
        float3 c_tr = load_work(coord + int2( 1, -1), max_coord);
        float3 c_l  = load_work(coord + int2(-1,  0), max_coord);
        float3 c_r  = load_work(coord + int2( 1,  0), max_coord);
        float3 c_bl = load_work(coord + int2(-1,  1), max_coord);
        float3 c_b  = load_work(coord + int2( 0,  1), max_coord);
        float3 c_br = load_work(coord + int2( 1,  1), max_coord);

        float3 mn_cross = min(c_c, min(min(c_t, c_b), min(c_l, c_r)));
        float3 mx_cross = max(c_c, max(max(c_t, c_b), max(c_l, c_r)));
        float3 mn_box = min(mn_cross, min(min(c_tl, c_tr), min(c_bl, c_br)));
        float3 mx_box = max(mx_cross, max(max(c_tl, c_tr), max(c_bl, c_br)));

        float3 mn = 0.5 * (mn_cross + mn_box);
        float3 mx = 0.5 * (mx_cross + mx_box);

        // Soft contrast-adaptive sharpening constrained by [0, 1] headroom.
        float3 amp = sqrt(saturate(min(mn, 1.0 - mx) / max(mx, 1e-5)));
        float peak = -sh / lerp(8.0, 5.0, sh);
        float3 w = amp * peak;

        float3 sharpened = (w * (c_t + c_b + c_l + c_r) + c_c) / (1.0 + 4.0 * w);
        col = saturate(sharpened);
    }

    float cl = saturate(clarity);
    if (cl > 0.0) {
        float2 inv_size = 1.0 / float2(width, height);
        float2 uv = v.uv;
        float2 d1 = 1.5 * inv_size;
        float2 d2 = 2.0 * inv_size;

        float3 b0 = to_work(sanitize(src.SampleLevel(samp_lin, uv + float2(-d1.x, -d1.y), 0)).rgb);
        float3 b1 = to_work(sanitize(src.SampleLevel(samp_lin, uv + float2( d1.x, -d1.y), 0)).rgb);
        float3 b2 = to_work(sanitize(src.SampleLevel(samp_lin, uv + float2(-d1.x,  d1.y), 0)).rgb);
        float3 b3 = to_work(sanitize(src.SampleLevel(samp_lin, uv + float2( d1.x,  d1.y), 0)).rgb);
        float3 b4 = to_work(sanitize(src.SampleLevel(samp_lin, uv + float2(-d2.x,  0.0 ), 0)).rgb);
        float3 b5 = to_work(sanitize(src.SampleLevel(samp_lin, uv + float2( d2.x,  0.0 ), 0)).rgb);
        float3 b6 = to_work(sanitize(src.SampleLevel(samp_lin, uv + float2( 0.0,  -d2.y), 0)).rgb);
        float3 b7 = to_work(sanitize(src.SampleLevel(samp_lin, uv + float2( 0.0,   d2.y), 0)).rgb);

        float3 blur = 0.125 * (b0 + b1 + b2 + b3 + b4 + b5 + b6 + b7);
        float y = work_luma(col);
        float detail = y - work_luma(blur);
        float mid_gate = smoothstep(0.0, 0.12, y) * smoothstep(1.0, 0.88, y);
        float soft_detail = detail / (1.0 + abs(detail) * 6.0);
        col = saturate(col + soft_detail * (cl * 0.45 * mid_gate));
    }

    return float4(from_work(col), saturate(center_raw.a));
}
"#;

    pub(super) fn compile_shader(source: &str, entry: PCSTR, target: PCSTR) -> windows::core::Result<Vec<u8>> {
        let mut code: Option<ID3DBlob> = None;
        let mut errors: Option<ID3DBlob> = None;
        // SAFETY: source, entry, and target pointers stay valid through D3DCompile; output blobs are ours.
        let res = unsafe {
            D3DCompile(
                source.as_ptr().cast(),
                source.len(),
                s!("upscale"),
                None,
                None,
                entry,
                target,
                0,
                0,
                &mut code,
                Some(&mut errors),
            )
        };
        if let Err(e) = res {
            if let Some(err) = errors {
                // SAFETY: valid error blob returned by D3DCompile.
                let msg = unsafe {
                    std::slice::from_raw_parts(err.GetBufferPointer().cast::<u8>(), err.GetBufferSize())
                };
                tracing::warn!("upscale shader compile failed: {}", String::from_utf8_lossy(msg));
            }
            return Err(e);
        }
        let blob = code.ok_or_else(windows::core::Error::empty)?;
        // SAFETY: valid compiled bytecode blob.
        let bytes = unsafe {
            std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
        };
        Ok(bytes.to_vec())
    }

    /// Maps a texture/backbuffer DXGI_FORMAT to `(typed_view_format, color_mode)`.
    pub(super) fn classify_format(fmt: DXGI_FORMAT) -> Option<(DXGI_FORMAT, u32)> {
        if fmt == DXGI_FORMAT_R8G8B8A8_UNORM
            || fmt == DXGI_FORMAT_R8G8B8A8_UNORM_SRGB
            || fmt == DXGI_FORMAT_R8G8B8A8_TYPELESS
        {
            Some((DXGI_FORMAT_R8G8B8A8_UNORM, COLOR_SDR))
        } else if fmt == DXGI_FORMAT_B8G8R8A8_UNORM
            || fmt == DXGI_FORMAT_B8G8R8A8_UNORM_SRGB
            || fmt == DXGI_FORMAT_B8G8R8A8_TYPELESS
        {
            Some((DXGI_FORMAT_B8G8R8A8_UNORM, COLOR_SDR))
        } else if fmt == DXGI_FORMAT_R10G10B10A2_UNORM || fmt == DXGI_FORMAT_R10G10B10A2_TYPELESS {
            Some((DXGI_FORMAT_R10G10B10A2_UNORM, COLOR_PQ))
        } else if fmt == DXGI_FORMAT_R16G16B16A16_FLOAT || fmt == DXGI_FORMAT_R16G16B16A16_TYPELESS {
            Some((DXGI_FORMAT_R16G16B16A16_FLOAT, COLOR_SCRGB))
        } else if fmt == DXGI_FORMAT_R11G11B10_FLOAT {
            Some((DXGI_FORMAT_R11G11B10_FLOAT, COLOR_SCRGB))
        } else {
            None
        }
    }

    struct ComputePass {
        root: ID3D12RootSignature,
        pso: ID3D12PipelineState,
        step: u32,
    }
    // SAFETY: D3D12 root signatures and pipeline states are free-threaded.
    unsafe impl Send for ComputePass {}
    // SAFETY: as above.
    unsafe impl Sync for ComputePass {}

    fn build_pass(device: &ID3D12Device, source: &str, entry: PCSTR) -> windows::core::Result<ComputePass> {
        let code = compile_shader(source, entry, s!("cs_5_0"))?;
        // SAFETY: `code` holds valid DXBC with an embedded root signature.
        unsafe {
            let root: ID3D12RootSignature = device.CreateRootSignature(0, &code)?;
            let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE {
                    pShaderBytecode: code.as_ptr().cast(),
                    BytecodeLength: code.len(),
                },
                ..Default::default()
            };
            let pso = device.CreateComputePipelineState(&desc)?;
            let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
            Ok(ComputePass { root, pso, step })
        }
    }

    struct UpscalePipeline {
        pass: ComputePass,
        heap: ID3D12DescriptorHeap,
        next_slot: AtomicUsize,
    }
    // SAFETY: D3D12 descriptor heaps and pipelines are free-threaded; slot writes
    // are spaced across UPSCALE_RING_SLOTS.
    unsafe impl Send for UpscalePipeline {}
    // SAFETY: as above.
    unsafe impl Sync for UpscalePipeline {}

    fn upscale_pipeline(device: &ID3D12Device) -> Option<&'static UpscalePipeline> {
        static PIPE: OnceLock<Option<UpscalePipeline>> = OnceLock::new();
        PIPE.get_or_init(|| {
            let pass = build_pass(device, UPSCALE_HLSL, s!("upscale_main"))
                .inspect_err(|e| tracing::warn!(error = %e, "upscale: failed to build Lanczos-2 pipeline"))
                .ok()?;
            // SAFETY: plain shader-visible descriptor heap creation.
            let heap = unsafe {
                device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: (UPSCALE_RING_SLOTS * 2) as u32,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
            }
            .inspect_err(|e| tracing::warn!(error = %e, "upscale: failed to create descriptor heap"))
            .ok()?;
            Some(UpscalePipeline { pass, heap, next_slot: AtomicUsize::new(0) })
        })
        .as_ref()
    }

    struct PostSlot {
        heap: ID3D12DescriptorHeap,
        scratch_in: Option<ID3D12Resource>,
        size: (u32, u32),
        format: DXGI_FORMAT,
    }

    struct PostState {
        root: ID3D12RootSignature,
        vs: Vec<u8>,
        ps: Vec<u8>,
        psos: Vec<(DXGI_FORMAT, ID3D12PipelineState)>,
        slots: Vec<PostSlot>,
        next: usize,
    }
    // SAFETY: D3D12 objects are free-threaded; PostState is guarded by a Mutex.
    unsafe impl Send for PostState {}

    impl PostState {
        fn pso_for(&mut self, device: &ID3D12Device, rtv_format: DXGI_FORMAT) -> Option<ID3D12PipelineState> {
            if let Some((_, pso)) = self.psos.iter().find(|(fmt, _)| *fmt == rtv_format) {
                return Some(pso.clone());
            }
            // SAFETY: `vs` and `ps` hold valid compiled DXBC matching `root`, and `root` outlives `desc`.
            let pso: ID3D12PipelineState = unsafe {
                let mut desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&self.root),
                    VS: D3D12_SHADER_BYTECODE {
                        pShaderBytecode: self.vs.as_ptr().cast(),
                        BytecodeLength: self.vs.len(),
                    },
                    PS: D3D12_SHADER_BYTECODE {
                        pShaderBytecode: self.ps.as_ptr().cast(),
                        BytecodeLength: self.ps.len(),
                    },
                    SampleMask: u32::MAX,
                    RasterizerState: D3D12_RASTERIZER_DESC {
                        FillMode: D3D12_FILL_MODE_SOLID,
                        CullMode: D3D12_CULL_MODE_NONE,
                        ..Default::default()
                    },
                    PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
                    NumRenderTargets: 1,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    ..Default::default()
                };
                desc.RTVFormats[0] = rtv_format;
                desc.BlendState.RenderTarget[0].RenderTargetWriteMask =
                    D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
                device.CreateGraphicsPipelineState(&desc)
            }
            .inspect_err(|e| tracing::warn!(error = %e, format = rtv_format.0, "upscale: failed to build CAS/clarity PSO"))
            .ok()?;
            self.psos.push((rtv_format, pso.clone()));
            Some(pso)
        }
    }

    static POST_STATE: OnceLock<Option<Mutex<PostState>>> = OnceLock::new();

    fn post_state(device: &ID3D12Device) -> Option<&'static Mutex<PostState>> {
        POST_STATE
            .get_or_init(|| {
                let vs = compile_shader(POST_HLSL, s!("post_vs"), s!("vs_5_1"))
                    .inspect_err(|e| tracing::warn!(error = %e, "upscale: failed to compile CAS/clarity VS"))
                    .ok()?;
                let ps = compile_shader(POST_HLSL, s!("post_ps"), s!("ps_5_1"))
                    .inspect_err(|e| tracing::warn!(error = %e, "upscale: failed to compile CAS/clarity PS"))
                    .ok()?;
                // SAFETY: `vs` holds valid DXBC with an embedded root signature.
                let root: ID3D12RootSignature = unsafe { device.CreateRootSignature(0, &vs) }
                    .inspect_err(|e| tracing::warn!(error = %e, "upscale: failed to create CAS/clarity root signature"))
                    .ok()?;
                Some(Mutex::new(PostState {
                    root,
                    vs,
                    ps,
                    psos: Vec::new(),
                    slots: Vec::with_capacity(POST_RING_SLOTS),
                    next: 0,
                }))
            })
            .as_ref()
    }

    fn make_scratch(
        device: &ID3D12Device,
        width: u32,
        height: u32,
        format: DXGI_FORMAT,
        flags: D3D12_RESOURCE_FLAGS,
        initial_state: D3D12_RESOURCE_STATES,
    ) -> windows::core::Result<ID3D12Resource> {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(width),
            Height: height,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: flags,
            ..Default::default()
        };
        let mut resource: Option<ID3D12Resource> = None;
        // SAFETY: valid heap properties, texture description, and output pointer.
        unsafe {
            device.CreateCommittedResource(
                &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                D3D12_HEAP_FLAG_NONE,
                &desc,
                initial_state,
                None,
                &mut resource,
            )?;
        }
        resource.ok_or_else(windows::core::Error::empty)
    }

    fn write_srv(
        device: &ID3D12Device,
        cpu_base: D3D12_CPU_DESCRIPTOR_HANDLE,
        src: &ID3D12Resource,
        src_fmt: DXGI_FORMAT,
    ) {
        let srv_desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: src_fmt,
            ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_SRV { MipLevels: 1, ..Default::default() },
            },
        };
        // SAFETY: live resource and descriptor handle inside a shader-visible heap.
        unsafe {
            device.CreateShaderResourceView(Some(src), Some(&srv_desc), cpu_base);
        }
    }

    fn is_typeless(fmt: DXGI_FORMAT) -> bool {
        fmt == DXGI_FORMAT_R8G8B8A8_TYPELESS
            || fmt == DXGI_FORMAT_B8G8R8A8_TYPELESS
            || fmt == DXGI_FORMAT_R10G10B10A2_TYPELESS
            || fmt == DXGI_FORMAT_R16G16B16A16_TYPELESS
    }

    fn write_srv_uav(
        device: &ID3D12Device,
        cpu_base: D3D12_CPU_DESCRIPTOR_HANDLE,
        step: u32,
        src: &ID3D12Resource,
        src_fmt: DXGI_FORMAT,
        dst: &ID3D12Resource,
        dst_fmt: DXGI_FORMAT,
    ) {
        let srv_desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: src_fmt,
            ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_SRV { MipLevels: 1, ..Default::default() },
            },
        };
        let uav_desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
            Format: dst_fmt,
            ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
            Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_UAV::default(),
            },
        };
        let uav_handle = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu_base.ptr + step as usize };
        // SAFETY: live resources and descriptor handles inside a shader-visible heap.
        unsafe {
            device.CreateShaderResourceView(Some(src), Some(&srv_desc), cpu_base);
            device.CreateUnorderedAccessView(Some(dst), None, Some(&uav_desc), uav_handle);
        }
    }

    fn uav_barrier(list: &ID3D12GraphicsCommandList) {
        let barrier = D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
            ..Default::default()
        };
        // SAFETY: open command list; UAV barrier needs no resource pointer.
        unsafe { list.ResourceBarrier(&[barrier]) };
    }

    /// Runs CAS sharpening + local clarity on `target` (assumed to be in
    /// `target_state` and returned to `target_state`), right before `Panel` and
    /// `Menu` overlays draw. Returns immediately without touching D3D12 when
    /// both `VICTORY_SHARPEN` and `VICTORY_CLARITY` are 0.
    pub(crate) fn apply_post(
        host: &Host,
        list: &ID3D12GraphicsCommandList,
        target: &ID3D12Resource,
        target_state: D3D12_RESOURCE_STATES,
        size: (u32, u32),
        format: DXGI_FORMAT,
    ) {
        let sh = super::sharpen();
        let cl = super::clarity();
        if sh <= 0.0 && cl <= 0.0 {
            return;
        }
        if size.0 == 0 || size.1 == 0 {
            return;
        }
        let Some((view_fmt, color_mode)) = classify_format(format) else {
            static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !WARNED.swap(true, Relaxed) {
                tracing::warn!(format = format.0, "upscale: post CAS/clarity skipped for unsupported backbuffer format");
            }
            return;
        };
        let Some(state_lock) = post_state(&host.device) else {
            return;
        };
        let mut state = state_lock.lock().unwrap_or_else(|e| e.into_inner());
        let (rtv_fmt, rtv_desc) = if is_typeless(format) {
            (
                view_fmt,
                Some(D3D12_RENDER_TARGET_VIEW_DESC {
                    Format: view_fmt,
                    ViewDimension: D3D12_RTV_DIMENSION_TEXTURE2D,
                    ..Default::default()
                }),
            )
        } else {
            (format, None)
        };
        let Some(pso) = state.pso_for(&host.device, rtv_fmt) else {
            return;
        };
        let slot_idx = state.next % POST_RING_SLOTS;
        state.next = state.next.wrapping_add(1);

        while state.slots.len() <= slot_idx {
            // SAFETY: plain 1-descriptor shader-visible heap creation.
            let Ok(heap) = (unsafe {
                host.device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: 1,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
            }) else {
                return;
            };
            state.slots.push(PostSlot {
                heap,
                scratch_in: None,
                size: (0, 0),
                format: DXGI_FORMAT_UNKNOWN,
            });
        }

        let root = state.root.clone();
        let slot = &mut state.slots[slot_idx];
        if slot.size != size || slot.format != view_fmt || slot.scratch_in.is_none() {
            if let Some(old) = slot.scratch_in.take() {
                crate::host::retire_resource(old);
            }
            let Ok(s_in) = make_scratch(
                &host.device,
                size.0,
                size.1,
                view_fmt,
                D3D12_RESOURCE_FLAG_NONE,
                D3D12_RESOURCE_STATE_COPY_DEST,
            ) else {
                return;
            };
            // SAFETY: `slot.heap` is a live shader-visible heap; write SRV only when `scratch_in` is (re)created.
            let cpu = unsafe { slot.heap.GetCPUDescriptorHandleForHeapStart() };
            write_srv(&host.device, cpu, &s_in, view_fmt);
            slot.scratch_in = Some(s_in);
            slot.size = size;
            slot.format = view_fmt;
        }

        let Some(s_in) = slot.scratch_in.as_ref() else { return };
        // SAFETY: live resources, RTV, and shader-visible heap on an open list.
        unsafe {
            if target_state != D3D12_RESOURCE_STATE_COPY_SOURCE {
                list.ResourceBarrier(&[crate::host::transition(
                    target,
                    target_state,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                )]);
            }
            list.CopyResource(s_in, target);
            list.ResourceBarrier(&[
                crate::host::transition(
                    s_in,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
                ),
                crate::host::transition(
                    target,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                ),
            ]);

            let rtv = host.rtv(Some(target), rtv_desc.as_ref());
            list.OMSetRenderTargets(1, Some(&rtv), false, None);
            list.SetDescriptorHeaps(&[Some(slot.heap.clone())]);
            list.SetGraphicsRootSignature(&root);
            list.SetPipelineState(&pso);
            let constants: [u32; 5] = [size.0, size.1, color_mode, sh.to_bits(), cl.to_bits()];
            list.SetGraphicsRoot32BitConstants(0, 5, constants.as_ptr().cast(), 0);
            let gpu = slot.heap.GetGPUDescriptorHandleForHeapStart();
            list.SetGraphicsRootDescriptorTable(1, gpu);
            list.IASetPrimitiveTopology(
                windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
            );
            list.RSSetViewports(&[D3D12_VIEWPORT {
                Width: size.0 as f32,
                Height: size.1 as f32,
                MaxDepth: 1.0,
                ..Default::default()
            }]);
            list.RSSetScissorRects(&[windows::Win32::Foundation::RECT {
                left: 0,
                top: 0,
                right: size.0 as i32,
                bottom: size.1 as i32,
            }]);
            list.DrawInstanced(3, 1, 0, 0);

            if target_state == D3D12_RESOURCE_STATE_RENDER_TARGET {
                list.ResourceBarrier(&[crate::host::transition(
                    s_in,
                    D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                )]);
            } else {
                list.ResourceBarrier(&[
                    crate::host::transition(
                        s_in,
                        D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                    ),
                    crate::host::transition(
                        target,
                        D3D12_RESOURCE_STATE_RENDER_TARGET,
                        target_state,
                    ),
                ]);
            }
        }
    }

    static DISPATCHED: AtomicU64 = AtomicU64::new(0);

    /// Records the Edge-Directed Lanczos-2 compute dispatch on `cmds` using
    /// pre-transitioned `src_tex` (`NON_PIXEL_SHADER_RESOURCE`) and `dst_tex`
    /// (`UNORDERED_ACCESS`).
    pub(super) fn record_upscale_dispatch(
        device: &ID3D12Device,
        cmds: &ID3D12GraphicsCommandList,
        src_tex: &ID3D12Resource,
        src_fmt: DXGI_FORMAT,
        dst_tex: &ID3D12Resource,
        dst_fmt: DXGI_FORMAT,
        render: [u32; 2],
        output: [u32; 2],
        color_mode: u32,
    ) -> bool {
        let Some(pipe) = upscale_pipeline(device) else {
            return false;
        };
        let slot = pipe.next_slot.fetch_add(1, Relaxed) % UPSCALE_RING_SLOTS;
        let offset = slot * 2 * pipe.pass.step as usize;
        // SAFETY: open command list, live textures, and non-overlapping descriptor ring slot.
        unsafe {
            let mut cpu = pipe.heap.GetCPUDescriptorHandleForHeapStart();
            let mut gpu = pipe.heap.GetGPUDescriptorHandleForHeapStart();
            cpu.ptr += offset;
            gpu.ptr += offset as u64;
            write_srv_uav(device, cpu, pipe.pass.step, src_tex, src_fmt, dst_tex, dst_fmt);

            cmds.SetDescriptorHeaps(&[Some(pipe.heap.clone())]);
            cmds.SetComputeRootSignature(&pipe.pass.root);
            cmds.SetPipelineState(&pipe.pass.pso);
            let constants: [u32; 6] = [render[0], render[1], output[0], output[1], color_mode, 0];
            cmds.SetComputeRoot32BitConstants(0, 6, constants.as_ptr().cast(), 0);
            cmds.SetComputeRootDescriptorTable(1, gpu);
            cmds.Dispatch(output[0].div_ceil(8), output[1].div_ceil(8), 1);
            uav_barrier(cmds);
        }
        true
    }

    /// Records the clean-room Edge-Directed Lanczos-2 compute upscaler onto the
    /// title's command list for `up`. Returns `false` if any texture, format,
    /// or state requirement is not met so the caller can fall back cleanly.
    pub fn upscale_compute(up: &Upscale) -> bool {
        let colour = up.resources[COLOUR].0;
        let output = up.resources[OUTPUT].0;
        if colour.is_null() || output.is_null() || colour == output {
            return false;
        }
        if up.camera.render.contains(&0) || up.camera.output.contains(&0) {
            return false;
        }
        if !crate::resource::is_resource(colour) || !crate::resource::is_resource(output) {
            return false;
        }
        let (Some(colour_copy), Some(output_copy)) =
            (crate::resource::host_copy(colour), crate::resource::host_copy(output))
        else {
            return false;
        };

        // SAFETY: live D3D12 host textures.
        let (src_desc, dst_desc) = unsafe { (colour_copy.texture.GetDesc(), output_copy.texture.GetDesc()) };
        let Some((src_fmt, src_mode)) = classify_format(src_desc.Format) else {
            return false;
        };
        let Some((dst_fmt, dst_mode)) = classify_format(dst_desc.Format) else {
            return false;
        };

        let srv_state = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE.0 as u32;
        let uav_state = D3D12_RESOURCE_STATE_UNORDERED_ACCESS.0 as u32;
        if crate::host::legal_state(&colour_copy.texture, srv_state) != srv_state
            || crate::host::legal_state(&output_copy.texture, uav_state) != uav_state
        {
            return false;
        }

        let Some(host) = crate::host::host() else {
            return false;
        };
        if upscale_pipeline(&host.device).is_none() {
            return false;
        }

        let up_copy = *up;
        let color_mode = if dst_mode == COLOR_SCRGB || src_mode == COLOR_SCRGB {
            COLOR_SCRGB
        } else if dst_mode == COLOR_PQ || src_mode == COLOR_PQ {
            COLOR_PQ
        } else {
            COLOR_SDR
        };

        crate::list::external(
            up_copy.list,
            Box::new(move |host_list| {
                // Force whole-struct capture so `Upscale`'s `Send` impl applies.
                let up = up_copy;
                let colour = up.resources[COLOUR].0;
                let output = up.resources[OUTPUT].0;
                let Some(host) = crate::host::host() else {
                    return false;
                };
                if crate::external::prepare_input(host_list, colour).is_none() {
                    return false;
                }
                let Some((src_tex, src_legal)) = crate::external::host_texture(host_list, colour, srv_state) else {
                    return false;
                };
                let Some((dst_tex, dst_legal)) = crate::external::host_texture(host_list, output, uav_state) else {
                    return false;
                };
                if src_legal != srv_state || dst_legal != uav_state {
                    return false;
                }
                host_list.keep(&src_tex);
                host_list.keep(&dst_tex);
                if !record_upscale_dispatch(
                    &host.device,
                    &host_list.list,
                    &src_tex,
                    src_fmt,
                    &dst_tex,
                    dst_fmt,
                    up.camera.render,
                    up.camera.output,
                    color_mode,
                ) {
                    return false;
                }
                crate::external::output_written(output);
                let count = DISPATCHED.fetch_add(1, Relaxed) + 1;
                if count == 1 {
                    tracing::info!(
                        render = ?up.camera.render,
                        output = ?up.camera.output,
                        src_format = src_fmt.0,
                        dst_format = dst_fmt.0,
                        color_mode,
                        "upscale: Edge-Directed Lanczos-2 compute upscaler active"
                    );
                }
                true
            }),
        )
    }
}

#[cfg(windows)]
#[allow(unused_imports, dead_code)]
pub(crate) use win::apply_post;
#[cfg(windows)]
pub use win::upscale_compute;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_upscaler_mode_names() {
        assert_eq!(Mode::from_name("auto"), Mode::Auto);
        assert_eq!(Mode::from_name(" AUTO "), Mode::Auto);
        assert_eq!(Mode::from_name("dlss"), Mode::Dlss);
        assert_eq!(Mode::from_name("lanczos"), Mode::Lanczos);
        assert_eq!(Mode::from_name("Lanczos-2"), Mode::Lanczos);
        assert_eq!(Mode::from_name("off"), Mode::Off);
        assert_eq!(Mode::from_name("0"), Mode::Off);
        assert_eq!(Mode::from_name(""), Mode::Unset);
        assert_eq!(Mode::from_name("unknown"), Mode::Unset);
    }

    #[test]
    fn parses_sharpen_and_clarity_values() {
        assert_eq!(parse_unit_float(""), 0.0);
        assert_eq!(parse_unit_float("0"), 0.0);
        assert_eq!(parse_unit_float("0.35"), 0.35);
        assert_eq!(parse_unit_float("1.0"), 1.0);
        assert_eq!(parse_unit_float("-0.5"), 0.0);
        assert_eq!(parse_unit_float("2.5"), 1.0);
        assert_eq!(parse_unit_float("NaN"), 0.0);
        assert_eq!(parse_unit_float("inf"), 0.0);
        assert_eq!(parse_unit_float("invalid"), 0.0);
    }

    #[test]
    fn live_config_sync_respects_unset_and_explicit_modes() {
        assert_eq!(Mode::from_u32(Mode::Unset as u32), Mode::Unset);
        assert_eq!(Mode::from_u32(Mode::Lanczos as u32), Mode::Lanczos);
        // Directly verify atomic live storage round-trip without mutating process env
        // in parallel test execution.
        ensure_init();
        let prev_mode = LIVE.mode.swap(Mode::Unset as u32, Relaxed);
        assert!(!interposing());
        assert!(!is_lanczos_active());

        LIVE.mode.store(Mode::Lanczos as u32, Relaxed);
        assert!(interposing());
        assert!(is_lanczos_active());

        LIVE.mode.store(Mode::Off as u32, Relaxed);
        assert!(!interposing());
        assert!(!is_lanczos_active());

        LIVE.mode.store(prev_mode, Relaxed);
    }

    #[cfg(windows)]
    #[test]
    fn compiles_upscale_and_post_shaders() {
        use windows::core::s;
        let upscale_dxbc =
            win::compile_shader(win::UPSCALE_HLSL, s!("upscale_main"), s!("cs_5_0"))
                .expect("upscale_main cs_5_0");
        let post_vs_dxbc =
            win::compile_shader(win::POST_HLSL, s!("post_vs"), s!("vs_5_1"))
                .expect("post_vs vs_5_1");
        let post_ps_dxbc =
            win::compile_shader(win::POST_HLSL, s!("post_ps"), s!("ps_5_1"))
                .expect("post_ps ps_5_1");
        assert!(upscale_dxbc.len() > 32);
        assert!(post_vs_dxbc.len() > 32);
        assert!(post_ps_dxbc.len() > 32);
    }

    #[cfg(all(windows, feature = "diagnostics"))]
    #[test]
    fn gpu_apply_post_cas_enhances_contrast_without_clipping() {
        use windows::Win32::Graphics::Direct3D12::*;
        use windows::Win32::Graphics::Dxgi::Common::*;

        let Some(host) = crate::host::host() else {
            eprintln!("skipping GPU post test: no D3D12 device");
            return;
        };
        let format = DXGI_FORMAT_R8G8B8A8_UNORM;
        let mut res: Option<ID3D12Resource> = None;
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: 4,
            Height: 4,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            ..Default::default()
        };
        // SAFETY: valid default-heap render target creation for test.
        unsafe {
            host.device
                .CreateCommittedResource(
                    &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                    D3D12_HEAP_FLAG_NONE,
                    &desc,
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                    None,
                    &mut res,
                )
                .unwrap();
        }
        let target = res.unwrap();
        let list = host.new_list().unwrap();
        let cmds = &list.list;

        let prev_sh = LIVE.sharpen.swap(0.8f32.to_bits(), Relaxed);
        let prev_cl = LIVE.clarity.swap(0.0f32.to_bits(), Relaxed);
        // SAFETY: open command list over live test texture.
        unsafe {
            let rtv = host.rtv(Some(&target), None);
            cmds.ClearRenderTargetView(rtv, &[0.25, 0.25, 0.25, 1.0], None);
            let center_rect = windows::Win32::Foundation::RECT { left: 1, top: 1, right: 2, bottom: 2 };
            cmds.ClearRenderTargetView(rtv, &[0.5, 0.5, 0.5, 1.0], Some(&[center_rect]));
            cmds.ResourceBarrier(&[crate::host::transition(
                &target,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )]);
            apply_post(host, cmds, &target, D3D12_RESOURCE_STATE_COPY_DEST, (4, 4), format);
            cmds.ResourceBarrier(&[crate::host::transition(
                &target,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            )]);
            let (buf, fp) = crate::capture::read_back(&host.device, cmds, &target).unwrap();
            list.close();
            host.execute(&[&list]);
            host.device.GetDeviceRemovedReason().unwrap();

            let mut mapped = std::ptr::null_mut();
            buf.Map(0, None, Some(&mut mapped)).unwrap();
            let row_pitch = fp.Footprint.RowPitch as usize;
            let ptr = mapped.cast::<u8>().add(fp.Offset as usize);
            let center_r = *ptr.add(row_pitch + 4);
            let corner_r = *ptr;
            buf.Unmap(0, None);
            assert!(
                center_r > 135 && corner_r <= 64,
                "expected CAS contrast boost (center={center_r}, corner={corner_r})"
            );
        }
        LIVE.sharpen.store(prev_sh, Relaxed);
        LIVE.clarity.store(prev_cl, Relaxed);
    }

    #[cfg(all(windows, feature = "diagnostics"))]
    #[test]
    fn gpu_lanczos_upscale_shader_executes_and_preserves_bounds() {
        use windows::Win32::Graphics::Direct3D12::*;
        use windows::Win32::Graphics::Dxgi::Common::*;

        let Some(host) = crate::host::host() else {
            eprintln!("skipping GPU Lanczos test: no D3D12 device");
            return;
        };
        let format = DXGI_FORMAT_R8G8B8A8_UNORM;
        let make_tex = |w: u64, h: u32, flags: D3D12_RESOURCE_FLAGS, state: D3D12_RESOURCE_STATES| {
            let mut res: Option<ID3D12Resource> = None;
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: w,
                Height: h,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Flags: flags,
                ..Default::default()
            };
            // SAFETY: valid test texture creation.
            unsafe {
                host.device
                    .CreateCommittedResource(
                        &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                        D3D12_HEAP_FLAG_NONE,
                        &desc,
                        state,
                        None,
                        &mut res,
                    )
                    .unwrap();
            }
            res.unwrap()
        };
        let src = make_tex(4, 4, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, D3D12_RESOURCE_STATE_RENDER_TARGET);
        let dst = make_tex(8, 8, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
        let list = host.new_list().unwrap();
        let cmds = &list.list;
        // SAFETY: open list over valid test resources.
        unsafe {
            let rtv = host.rtv(Some(&src), None);
            cmds.ClearRenderTargetView(rtv, &[0.2, 0.2, 0.2, 1.0], None);
            let right = windows::Win32::Foundation::RECT { left: 2, top: 0, right: 4, bottom: 4 };
            cmds.ClearRenderTargetView(rtv, &[0.8, 0.8, 0.8, 1.0], Some(&[right]));
            cmds.ResourceBarrier(&[crate::host::transition(
                &src,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            )]);

            assert!(win::record_upscale_dispatch(
                &host.device,
                cmds,
                &src,
                format,
                &dst,
                format,
                [4, 4],
                [8, 8],
                0,
            ));
            cmds.ResourceBarrier(&[crate::host::transition(
                &dst,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            )]);
            let (buf, fp) = crate::capture::read_back(&host.device, cmds, &dst).unwrap();
            list.close();
            host.execute(&[&list]);
            host.device.GetDeviceRemovedReason().unwrap();

            let mut mapped = std::ptr::null_mut();
            buf.Map(0, None, Some(&mut mapped)).unwrap();
            let ptr = mapped.cast::<u8>().add(fp.Offset as usize);
            let left_r = *ptr;
            let right_r = *ptr.add(7 * 4);
            buf.Unmap(0, None);
            assert!((left_r as i32 - 51).abs() <= 2, "left={left_r}");
            assert!((right_r as i32 - 204).abs() <= 2, "right={right_r}");
        }
    }
}
