//! Tray integration helpers that translate the client's theme into the badge
//! colors used by the notification-area icon.

use vrt_shell_windows::BadgeColors;
use vrt_themes::Palette;

/// The tray never invents colors: the badge uses the active theme's success,
/// warning and muted tones, ringed with the theme background.
pub fn badge_colors(palette: &Palette) -> BadgeColors {
    let bytes = |value: vrt_themes::Rgb| [value.0, value.1, value.2];
    BadgeColors {
        online: bytes(palette.success),
        pending: bytes(palette.warning),
        offline: bytes(palette.muted),
        outline: bytes(palette.background),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badge_colors_follow_the_theme() {
        let theme = vrt_themes::builtin_themes();
        let palette = &theme[0].palette;
        let colors = badge_colors(palette);
        assert_eq!(
            colors.online,
            [palette.success.0, palette.success.1, palette.success.2]
        );
        assert_eq!(
            colors.offline,
            [palette.muted.0, palette.muted.1, palette.muted.2]
        );
        assert_eq!(
            colors.outline,
            [
                palette.background.0,
                palette.background.1,
                palette.background.2
            ]
        );
        // Every built-in theme must produce distinct badge states.
        for theme in &vrt_themes::builtin_themes() {
            let colors = badge_colors(&theme.palette);
            assert_ne!(colors.online, colors.offline, "{}", theme.name);
            assert_ne!(colors.pending, colors.offline, "{}", theme.name);
        }
    }
}
