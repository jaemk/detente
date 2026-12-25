//! Comments laid out and drawn only while they are in view: the time to draw a long conversation is
//! that of what is seen of it.

use std::hash::{DefaultHasher, Hash, Hasher as _};

use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, ParentElement, Pixels, Styled, Window, div, px,
    relative, size,
};

/// `child`, as wide as what it is in, laid out and drawn only while in view once its height is
/// known: until then, and when `of` (what its height turns on) is another, it is with the rest. One
/// that got another height while out of view takes it when it comes into view.
pub(crate) fn in_view(id: impl Into<ElementId>, of: impl Hash, child: impl IntoElement) -> InView {
    let mut hasher = DefaultHasher::new();
    of.hash(&mut hasher);
    InView {
        id: id.into(),
        of: hasher.finish(),
        child: Some(div().w_full().child(child).into_any_element()),
    }
}

pub(crate) struct InView {
    id: ElementId,
    of: u64,
    child: Option<AnyElement>,
}

/// The size the child had when it was last laid out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Known {
    of: u64,
    width: Pixels,
    height: Pixels,
}

/// Whether two lengths are not the same but for how they were rounded.
fn differ(a: Pixels, b: Pixels) -> bool {
    (a - b).abs() >= px(1.)
}

/// Keeps `known` of the element with `id`.
fn keep(id: &GlobalElementId, known: Option<Known>, window: &mut Window) {
    window.with_element_state(id, |_: Option<Option<Known>>, _| ((), known));
}

/// Has the window drawn again: asked for while drawing, it would not be.
fn draw_again(window: &mut Window, cx: &mut App) {
    window.defer(cx, |window, _| window.refresh());
}

impl Element for InView {
    /// What it was laid out as, when without its child.
    type RequestLayoutState = Option<Known>;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Option<Known>) {
        let known = id.and_then(|id| {
            window.with_element_state(id, |known: Option<Option<Known>>, _| {
                (known.flatten(), known.flatten())
            })
        });
        let known = known.filter(|known| known.of == self.of);
        if let (None, Some(child)) = (known, self.child.as_mut()) {
            return (child.request_layout(window, cx), None);
        }
        let height = known.map_or(px(0.), |known| known.height);
        let style = gpui::Style {
            size: size(relative(1.).into(), height.into()),
            flex_shrink: 0.,
            ..gpui::Style::default()
        };
        (window.request_layout(style, [], cx), known)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        was: &mut Option<Known>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (Some(id), Some(child)) = (id, self.child.as_mut()) else {
            return;
        };
        let known = Known {
            of: self.of,
            width: bounds.size.width,
            height: bounds.size.height,
        };
        let Some(laid_out) = *was else {
            child.prepaint(window, cx);
            return keep(id, Some(known), window);
        };
        let resized = differ(laid_out.width, known.width);
        if resized {
            // All of them are laid out again, as what is above decides where the rest are.
            keep(id, None, window);
            draw_again(window, cx);
        }
        if !bounds.intersects(&window.content_mask().bounds) {
            self.child = None;
            return;
        }
        let room = size(
            AvailableSpace::Definite(known.width),
            AvailableSpace::MinContent,
        );
        let height = child.layout_as_root(room, window, cx).height;
        child.prepaint_at(bounds.origin, window, cx);
        if !resized && differ(height, laid_out.height) {
            keep(id, Some(Known { height, ..known }), window);
            draw_again(window, cx);
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Option<Known>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(child) = &mut self.child {
            child.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{
        Context, InteractiveElement, Render, ScrollHandle, StatefulInteractiveElement,
        TestAppContext, VisualTestContext, canvas, point,
    };

    use super::*;

    /// Thirty boxes, 40 pixels high each but the one that `grown` names, in 200 pixels.
    struct List {
        scroll: ScrollHandle,
        grown: Option<usize>,
        drawn: Rc<RefCell<Vec<usize>>>,
    }

    impl Render for List {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let boxes = (0..30).map(|i| {
                let drawn = self.drawn.clone();
                let height = if self.grown == Some(i) { 100. } else { 40. };
                let note = canvas(move |_, _, _| drawn.borrow_mut().push(i), |_, _, _, _| {});
                in_view(("box", i), (), div().h(px(height)).child(note))
            });
            div()
                .id("list")
                .h(px(200.))
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .child(gpui::component::v_flex().children(boxes))
        }
    }

    #[gpui::test]
    fn what_is_out_of_view_is_not_drawn_and_keeps_its_height(cx: &mut TestAppContext) {
        let drawn = Rc::new(RefCell::new(Vec::new()));
        let (list, cx) = cx.add_window_view(|_, _| List {
            scroll: ScrollHandle::new(),
            grown: None,
            drawn: drawn.clone(),
        });
        // What the next frames draw, and how far it scrolls.
        let again = |cx: &mut VisualTestContext| {
            drawn.borrow_mut().clear();
            list.update(cx, |_, cx| cx.notify());
            cx.run_until_parked();
            let mut all = std::mem::take(&mut *drawn.borrow_mut());
            all.sort_unstable();
            all.dedup();
            let end = list.read_with(cx, |list, _| list.scroll.max_offset().y);
            (all, end)
        };
        cx.run_until_parked();
        assert_eq!(again(cx), ((0..5).collect(), px(1000.)));
        let to = |cx: &mut VisualTestContext, y: f32| {
            list.update(cx, |list, _| list.scroll.set_offset(point(px(0.), px(-y))));
        };
        to(cx, 420.);
        assert_eq!(again(cx), ((10..16).collect(), px(1000.)));

        // One that grows out of view takes its height once it is seen.
        list.update(cx, |list, _| list.grown = Some(3));
        assert_eq!(again(cx).1, px(1000.));
        to(cx, 0.);
        assert_eq!(again(cx).1, px(1060.));
        to(cx, 420.);
        assert_eq!(again(cx), ((9..14).collect(), px(1060.)));
    }
}
