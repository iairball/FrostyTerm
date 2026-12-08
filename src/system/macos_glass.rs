use crate::config::Config;
use winit::window::Window;

/// Cached signature of the native macOS glass configuration applied to a window so repeated
/// frames/resizes avoid re-creating AppKit views unless properties change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppliedMacOsGlassState {
    pub enabled: bool,
    pub radius_tenths: u32,
    pub tint_rgba: (u8, u8, u8, u8),
    pub light_theme: bool,
}

/// Computes a subtle AppKit tint color matching the active FrostyTerm theme and opacity.
pub fn liquid_glass_tint_rgba(cfg: &Config, is_snapped_or_tiled: bool) -> (u8, u8, u8, u8) {
    let blend = |base: u8, acc: u8| -> u8 {
        ((base as f32 * 0.84) + (acc as f32 * 0.16))
            .round()
            .clamp(0.0, 255.0) as u8
    };
    let r = blend(cfg.bg_color[0], cfg.accent_color[0]);
    let g = blend(cfg.bg_color[1], cfg.accent_color[1]);
    let b = blend(cfg.bg_color[2], cfg.accent_color[2]);
    let op = cfg.effective_opacity(is_snapped_or_tiled);
    let alpha = (op * 52.0).round().clamp(12.0, 58.0) as u8;
    (r, g, b, alpha)
}

/// Synchronizes native macOS Liquid Glass (`NSGlassEffectView` on macOS 26+, falling back to
/// `NSVisualEffectView` on older macOS versions) with `cfg`. Returns whether native Liquid Glass
/// / vibrancy is actively managing the behind-window glass surface.
pub fn sync_macos_liquid_glass(
    window: &Window,
    cfg: &Config,
    is_snapped_or_tiled: bool,
    cached_state: &mut Option<AppliedMacOsGlassState>,
) -> bool {
    let enabled = cfg!(target_os = "macos") && cfg.effective_macos_liquid_glass(is_snapped_or_tiled);
    let radius = cfg.effective_border_radius(is_snapped_or_tiled);
    let target = AppliedMacOsGlassState {
        enabled,
        radius_tenths: (radius * 10.0).round().clamp(0.0, 1000.0) as u32,
        tint_rgba: liquid_glass_tint_rgba(cfg, is_snapped_or_tiled),
        light_theme: cfg.is_light_theme(),
    };

    if *cached_state == Some(target) {
        return target.enabled;
    }

    #[cfg(target_os = "macos")]
    apply_macos_native_glass(window, target);

    #[cfg(not(target_os = "macos"))]
    let _ = window;

    *cached_state = Some(target);
    target.enabled
}

#[cfg(target_os = "macos")]
fn apply_macos_native_glass(window: &Window, state: AppliedMacOsGlassState) {
    use window_vibrancy::{
        LiquidGlassOptions, NSGlassEffectViewStyle, NSVisualEffectMaterial, NSVisualEffectState,
        apply_liquid_glass, apply_vibrancy, clear_liquid_glass, clear_vibrancy,
    };

    // Always clear previous vibrancy/glass views so repeated config updates never stack subviews.
    let _ = clear_liquid_glass(window);
    let _ = clear_vibrancy(window);

    if !state.enabled {
        return;
    }

    let radius = state.radius_tenths as f64 / 10.0;
    let options = LiquidGlassOptions::new(NSGlassEffectViewStyle::Clear)
        .radius(radius)
        .tint_color(state.tint_rgba);

    if let Err(err) = apply_liquid_glass(window, options) {
        log::debug!("apply_liquid_glass unavailable ({err}); falling back to NSVisualEffectView");
        let material = if state.light_theme {
            NSVisualEffectMaterial::UnderWindowBackground
        } else {
            NSVisualEffectMaterial::HudWindow
        };
        if let Err(v_err) = apply_vibrancy(
            window,
            material,
            Some(NSVisualEffectState::FollowsWindowActiveState),
            Some(radius),
        ) {
            log::warn!("apply_vibrancy fallback failed: {v_err}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ThemePreset;

    #[test]
    fn tint_rgba_respects_theme_and_subtle_alpha_bounds() {
        let mut cfg = Config::default();
        let (_, _, _, a_dark) = liquid_glass_tint_rgba(&cfg, false);
        assert!((12..=58).contains(&a_dark));

        let light = ThemePreset::by_name("Solarized Light").expect("solarized light exists");
        cfg.apply_theme(&light);
        let (r, g, b, a_light) = liquid_glass_tint_rgba(&cfg, false);
        assert!((12..=58).contains(&a_light));
        assert!(r > 180 && g > 180 && b > 150);
    }
}
