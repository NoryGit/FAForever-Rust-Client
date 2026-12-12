//! The window's type scale, matched to the web client's.
//!
//! GPUI Component sizes its controls in rems and sets the window's rem to the
//! theme's font size. With the client's 14 px body that made every kit
//! control an eighth smaller than the web client's: button and menu text at
//! 12.25 px instead of 14, a medium button 28 px tall instead of 32. The web
//! client keeps the browser's 16 px rem and sets 14 px on the body.
//!
//! This plugin does the same. It runs after the kit's own root plugin, so its
//! 16 px rem wins, in both densities. The web's compact density sets 13 px
//! on the page but sizes its buttons, fields and menus in pixels, so they keep
//! their 32 px; a rem that followed the body would have shrunk every kit
//! control by 7 % there. The one cost is the kit's own control labels, which
//! it sets to `text_sm` (0.875 rem, 14 px) on an inner element nothing outside
//! can restyle: they stay at 14 px in compact, where the web's are 13.
//!
//! The window's text is pinned to the body size, so text that sets no size of
//! its own is 14 px (13 compact). The line height is the web body's 1.45 too.

use std::sync::atomic::{AtomicU32, Ordering};

use gpui_kit::*;

use crate::theme::tokens;

/// The browser's rem, which the web client never changes for its controls.
pub const REM: Pixels = px(16.);

/// The web body's `line-height`.
const LINE_HEIGHT: f32 = 1.45;

/// The body size of the theme last drawn, as `f32` bits, for [`body`].
static BODY: AtomicU32 = AtomicU32::new(14f32.to_bits());

/// The body text size as a rem length, for the few elements that used the
/// kit's `text_base` (one rem) to mean "body text" when the rem was the body.
/// Follows the density: 14 px, or 13 px compact.
pub fn body() -> Rems {
    in_rems(f32::from_bits(BODY.load(Ordering::Relaxed)))
}

/// A text size in pixels as a length in the window's rems.
fn in_rems(size: f32) -> Rems {
    rems(size / f32::from(REM))
}

/// Registered once after `gpui_kit::init`, before any window opens.
pub fn install(cx: &mut App) {
    base::Root::register_plugin::<TextScale>(cx, |_, _| TextScale);
}

pub struct TextScale;

impl Render for TextScale {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

impl base::RootPlugin for TextScale {
    fn prepare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        BODY.store(f32::from(tokens(cx).font_size).to_bits(), Ordering::Relaxed);
        window.set_rem_size(REM);
    }

    fn style(&self, surface: &mut Stateful<Div>, _window: &mut Window, cx: &mut App) {
        let body = tokens(cx).font_size;
        let text = &mut surface.style().text;
        text.font_size = Some(body.into());
        // The web body's line height; GPUI's default is the golden ratio,
        // which made every line box a tenth taller than the web client's.
        text.line_height = Some(relative(LINE_HEIGHT));
    }
}

#[cfg(test)]
mod tests {
    use super::{in_rems, REM};

    #[test]
    fn controls_keep_the_webs_size_and_body_text_follows_the_density() {
        // A medium kit button (2 rem) is the web's 32 px, and `text_sm`
        // (0.875 rem) is the web's 14 px body.
        assert!((f32::from(REM) * 2. - 32.).abs() < 0.001);
        assert!((f32::from(REM) * 0.875 - 14.).abs() < 0.001);
        // Body text in both densities, against the same rem.
        for size in [14., 13.] {
            assert!((in_rems(size).0 * f32::from(REM) - size).abs() < 0.001);
        }
    }
}
