//! A cover keeps its place across the shelf, the game's page and the full-window launch.
//! Only the rectangles survive a frame. The stream never has to draw or wait for this.

use super::{CoverAt, Id, Rect, transition};
use egui::Context;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Bounds {
    pub cover: Rect,
    pub art: Rect,
}

#[derive(Clone, Copy)]
struct Last {
    game: Id,
    window: Rect,
    launching: bool,
    shown: Bounds,
    from: Option<Bounds>,
}

fn last() -> Id {
    Id::unique("stage-movement")
}

/// Only a real press supplies a shelf origin. Hovering and scrolling leave no trail.
pub(in crate::ui) fn selected(ctx: &Context, host: u64, app: u32, cover: Rect) {
    let window = ctx.content_rect();
    let game = Id::unique(("stage", host, app));
    let shown = Bounds { cover, art: cover };
    let origin = Last {
        game,
        window,
        launching: false,
        shown,
        from: Some(shown),
    };
    transition::begin(ctx, last());
    ctx.data_mut(|d| d.insert_temp(last(), origin));
}

/// Layout, focus and hit targets all use the final bounds. A resize, another title or an
/// unseen window finishes the move. A quick Back starts from the actual last painted frame.
pub(super) fn place(ctx: &Context, game: Id, at: CoverAt, target: Bounds) -> Bounds {
    let window = ctx.content_rect();
    let launching = matches!(at, CoverAt::Launch(_));
    let id = last();
    let previous = ctx.data(|d| d.get_temp::<Last>(id)).filter(|was| {
        was.game == game && was.window == window && window.intersects(was.shown.cover)
    });
    let from = previous.and_then(|was| {
        if launching != was.launching {
            transition::begin(ctx, id);
            Some(was.shown)
        } else {
            was.from
        }
    });
    let mut next = Last {
        game,
        window,
        launching,
        shown: target,
        from: None,
    };
    let t = if from.is_some() && !crate::gui::unseen(ctx) {
        transition::begun(ctx, id)
    } else {
        1.0
    };
    if let Some(from) = from
        && t < 1.0
    {
        let lerp =
            |a: Rect, b: Rect| Rect::from_min_max(a.min.lerp(b.min, t), a.max.lerp(b.max, t));
        next.from = Some(from);
        next.shown = Bounds {
            cover: lerp(from.cover, target.cover),
            art: lerp(from.art, target.art),
        };
    }
    ctx.data_mut(|d| d.insert_temp(id, next));
    next.shown
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Pos2, RawInput, pos2, vec2};

    fn frame(ctx: &Context, time: f64, mut add: impl FnMut()) {
        let mut output = ctx.run_ui(
            RawInput {
                time: Some(time),
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 750.0))),
                ..Default::default()
            },
            |_| add(),
        );
        output.textures_delta.clear();
    }

    fn bounds(h: f32) -> Bounds {
        Bounds {
            art: Rect::from_min_size(Pos2::ZERO, vec2(900.0, h)),
            cover: Rect::from_min_size(pos2(500.0, 50.0), vec2(h * 0.32, h * 0.5)),
        }
    }

    #[test]
    fn the_cover_grows_from_the_selected_tile_and_can_reverse_during_a_launch() {
        let ctx = Context::default();
        let game = Id::unique(("stage", 10u64, 7u32));
        let tile = Rect::from_min_size(pos2(100.0, 420.0), vec2(90.0, 135.0));
        let page = || place(&ctx, game, CoverAt::Page(350.0), bounds(400.0));
        let launch = || place(&ctx, game, CoverAt::Launch(700.0), bounds(750.0));
        frame(&ctx, 0.0, || selected(&ctx, 10, 7, tile));
        frame(&ctx, 0.01, || {
            assert!((tile.left()..500.0).contains(&page().cover.left()))
        });
        frame(&ctx, 0.3, || assert_eq!(page(), bounds(400.0)));
        frame(&ctx, 0.4, || assert_eq!(launch(), bounds(400.0)));
        let mut midway = bounds(0.0);
        frame(&ctx, 0.46, || midway = launch());
        assert!((400.0..750.0).contains(&midway.art.height()));
        frame(&ctx, 0.47, || assert_eq!(page(), midway));
        frame(&ctx, 0.8, || assert_eq!(page(), bounds(400.0)));
        frame(&ctx, 1.0, || {
            launch();
        });
        frame(&ctx, 1.3, || assert_eq!(launch(), bounds(750.0)));
        frame(&ctx, 300.0, || assert_eq!(page(), bounds(750.0)));
        frame(&ctx, 300.3, || assert_eq!(page(), bounds(400.0)));
    }

    #[test]
    fn another_game_or_reduced_motion_never_reuses_a_cover_position() {
        let ctx = Context::default();
        frame(&ctx, 0.0, || selected(&ctx, 10, 7, bounds(200.0).cover));
        let game = Id::unique(("stage", 11u64, 7u32));
        frame(&ctx, 0.02, || {
            assert_eq!(
                place(&ctx, game, CoverAt::Page(350.0), bounds(400.0)),
                bounds(400.0)
            )
        });
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        frame(&ctx, 0.04, || {
            assert_eq!(
                place(&ctx, game, CoverAt::Launch(700.0), bounds(750.0)),
                bounds(750.0)
            )
        });
    }
}
