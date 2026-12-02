//! Resolves the faces of the default font before the first frame asks for them.
//!
//! The first draw of a page resolves the default family at each weight it uses (CoreText loads the family and matches a
//! face), and measured at the start of a Mailbox window that is ~6.5 ms of the first draw on the main thread. The text
//! system keeps what it resolved and is safe to call from any thread, so a thread started before the AppKit launch
//! resolves them while the main thread is busy with AppKit, and the draw finds them. Nothing is rasterised: glyphs cost
//! atlas memory, and a face that is resolved costs one entry.

use std::sync::Arc;
use std::thread::JoinHandle;

use gpui::{Font, FontWeight, TextStyle, TextSystem};

/// The weights a page asks for first: regular text, medium, and the two bolds.
const WEIGHTS: [FontWeight; 4] = [FontWeight::NORMAL, FontWeight::MEDIUM, FontWeight::SEMIBOLD, FontWeight::BOLD];

/// What a page without a `font-family` draws in, in each of [`WEIGHTS`]. The family is the one GPUI's own default text
/// style has, so this follows it, and the rest of a font (features, fallbacks) is what `TextStyle::font` makes of it,
/// because the text system keys what it resolved by the whole font.
fn default_fonts() -> Vec<Font> {
    WEIGHTS
        .iter()
        .map(|weight| {
            let mut style = TextStyle::default();
            style.font_weight = *weight;
            style.font()
        })
        .collect()
}

/// Resolves the default font at each weight in the text system's own cache.
pub(crate) fn resolve(text_system: &TextSystem) {
    text_system.prewarm_fonts(&default_fonts());
}

/// Starts [`resolve`] on its own thread. It is not joined: the main thread's draw takes a face either from the cache or
/// resolves it itself, so the thread only ever saves it work.
pub(crate) fn start(text_system: Arc<TextSystem>) -> JoinHandle<()> {
    std::thread::Builder::new()
        .name("ghia-font-prewarm".to_owned())
        .spawn(move || resolve(&text_system))
        .expect("the font prewarm thread starts")
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    /// The fonts the text system has kept an id for. Ids are handed out in order from 0 by the platform.
    fn resolved(text_system: &TextSystem) -> Vec<Font> {
        (0..64).filter_map(|id| text_system.get_font_for_id(gpui::FontId(id))).collect()
    }

    #[test]
    fn the_thread_resolves_the_default_font_at_every_weight_into_the_shared_cache() {
        let text_system = crate::text::font_check::platform_text_system_for_tests();
        assert!(resolved(&text_system).is_empty(), "a fresh text system has resolved nothing");

        start(text_system.clone()).join().expect("the prewarm thread does not panic");

        let kept = resolved(&text_system);
        for font in default_fonts() {
            assert!(kept.contains(&font), "{:?} at {} is in the cache after the prewarm", font.family, font.weight.0);
        }
    }

    /// The font the text system resolved first while a page with no `font-family` and text at `weight` was drawn. The test
    /// platform's text system gives every font the same id, so the first resolution is the one asked for.
    fn font_a_page_without_a_family_shapes_with(cx: &mut gpui::TestAppContext, weight: u32) -> Font {
        use std::sync::{Arc, Mutex};

        use gpui::AppContext as _;

        use crate::retained_tree::RetainedTree;

        let tree = Arc::new(Mutex::new(RetainedTree::new()));
        {
            let mut tree = tree.lock().unwrap();
            let style: crate::style::StyleDesc = serde_json::from_value(serde_json::json!({ "fontWeight": weight })).unwrap();
            tree.create_element(1, "div".to_owned());
            tree.set_style_desc(1, style);
            tree.set_root(1);
            tree.create_element(2, "#text".to_owned());
            tree.set_text(2, "Hello".to_owned());
            tree.append_child(1, 2);
        }
        let window = cx.add_window(|window, _| {
            crate::events::enable_dom_hit_testing(window);
            crate::renderer::GpuixView::new(
                tree,
                None,
                "test".to_owned(),
                crate::text::SharedSelection::default(),
                crate::events::state::PointerRequests::default(),
            )
        });
        cx.update_window(window.into(), |_, window, app| {
            window.refresh();
            window.draw(app).clear(app);
            app.text_system().get_font_for_id(gpui::FontId(1)).expect("drawing text resolved a font")
        })
        .unwrap()
    }

    fn assert_prewarmed(weight: FontWeight, cx: &mut gpui::TestAppContext) {
        let drawn = font_a_page_without_a_family_shapes_with(cx, weight.0 as u32);
        assert!(default_fonts().contains(&drawn), "{:?} at {} is not among the prewarmed fonts", drawn.family, drawn.weight.0);
        assert_eq!(drawn.weight, weight);
    }

    #[gpui::test]
    fn the_font_a_page_without_a_font_family_shapes_with_is_a_prewarmed_regular(cx: &mut gpui::TestAppContext) {
        assert_prewarmed(FontWeight::NORMAL, cx);
    }

    #[gpui::test]
    fn the_font_a_page_without_a_font_family_shapes_with_is_a_prewarmed_medium(cx: &mut gpui::TestAppContext) {
        assert_prewarmed(FontWeight::MEDIUM, cx);
    }

    #[gpui::test]
    fn the_font_a_page_without_a_font_family_shapes_with_is_a_prewarmed_semibold(cx: &mut gpui::TestAppContext) {
        assert_prewarmed(FontWeight::SEMIBOLD, cx);
    }

    #[gpui::test]
    fn the_font_a_page_without_a_font_family_shapes_with_is_a_prewarmed_bold(cx: &mut gpui::TestAppContext) {
        assert_prewarmed(FontWeight::BOLD, cx);
    }
}
