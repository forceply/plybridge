//! Reveal newly focused workspace controls in the outer vertical scroll area.
//! The transparent element delegates its child's *same* layout ID, paint and
//! accessibility. This captures the real control bounds, including nested
//! wrapped rows, rather than guessing a section position.
use crate::focus_geometry::reveal_offset;
use gpui_kit::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[derive(Clone, Copy, PartialEq)]
struct LayoutGeometry {
    text_scale: u32,
    viewport: Size<Pixels>,
}

#[derive(Clone, Default)]
pub(crate) struct FocusReveal {
    pub(crate) scroll: ScrollHandle,
    handled: Rc<RefCell<Option<WeakFocusHandle>>>,
    geometry: Rc<Cell<Option<LayoutGeometry>>>,
}

impl FocusReveal {
    /// Discard a previous identity if focus was cleared or moved to an
    /// unwrapped element; the next focused wrapper can claim its own bounds.
    pub(crate) fn begin_render(&self, window: &Window, cx: &App, text_scale: u32) {
        // Explicit text-scale and window-size changes can move an unchanged
        // focused control outside the viewport. Reassess it once per reflow,
        // but never on ordinary progress/repaint or wheel scrolling.
        let geometry = Some(LayoutGeometry {
            text_scale,
            viewport: window.viewport_size(),
        });
        let reflowed = self.geometry.replace(geometry) != geometry;
        let current = window.focused(cx).map(|focus| focus.downgrade());
        let mut handled = self.handled.borrow_mut();
        if reflowed || *handled != current {
            *handled = None;
        }
    }

    /// A user-driven table selection can change the surrounding detail
    /// panel's height without changing focus. Reveal that same table once
    /// after layout, just as for a user-requested text-size reflow. Ordinary
    /// repaint and manual wheel scrolling still never reset this gate.
    pub(crate) fn selection_reflow(&self) {
        *self.handled.borrow_mut() = None;
    }

    pub(crate) fn wrap(&self, child: impl IntoElement) -> FocusedElement {
        FocusedElement {
            child: child.into_any_element(),
            reveal: self.clone(),
        }
    }

    fn reveal_target(&self, focus: FocusHandle, bounds: Bounds<Pixels>, window: &mut Window) {
        // The focused element may be re-prepainted on wheel scrolling or
        // asynchronous progress. Never snap back solely because it reappears.
        // Only keep the weak identity. A conditional control may disappear
        // and must be free to release its actual focus handle normally.
        let focus = focus.downgrade();
        if self.handled.borrow().as_ref() == Some(&focus) {
            return;
        }
        *self.handled.borrow_mut() = Some(focus.clone());
        let scroll = self.scroll.clone();
        let viewport = scroll.bounds();
        let before = scroll.offset();
        let y = reveal_offset(
            before.y.as_f32(),
            scroll.max_offset().y.as_f32(),
            (viewport.top().as_f32(), viewport.bottom().as_f32()),
            (bounds.top().as_f32(), bounds.bottom().as_f32()),
            4.,
        );
        if (y - before.y.as_f32()).abs() < 0.5 {
            return;
        }
        // Do not mutate an ancestor's scroll state while its child is in
        // prepaint. Apply after the rendered frame, only if the target is
        // still focused and the user has not independently scrolled away.
        window.on_next_frame(move |window, _| {
            if !focus
                .upgrade()
                .is_some_and(|focus| focus.is_focused(window) && focus.is_rendered(window))
                || scroll.offset() != before
            {
                return;
            }
            let mut after = before;
            after.y = px(y).clamp(-scroll.max_offset().y, px(0.));
            scroll.set_offset(after);
            window.refresh();
        });
    }
}

/// An invisible, layout-transparent element adds no role, hitbox, focus stop,
/// view state or geometry; the child keeps its original ID and accessible tree.
pub(crate) struct FocusedElement {
    child: AnyElement,
    reveal: FocusReveal,
}

impl Element for FocusedElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        // GPUI returns the exact focused descendant assigned while prepainting
        // this child. No duplicated per-button focus handles are necessary.
        if let Some(focus) = self.child.prepaint(window, cx) {
            self.reveal.reveal_target(focus, bounds, window);
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}
