//! Events: Blitz's `EventDriver` hit-tests, tracks hover and focus and runs the defaults; its handler hook
//! (`EventHandler`) is where the JS listeners run. Blitz hands the handler the chain of nodes once per
//! event; capture and bubbling are done in JS (`prelude.js`), and `preventDefault` / `stopPropagation` go
//! back to Blitz through `EventState`.

use super::{JsFault, Shared};
use blitz_dom::{Document, EventDriver, EventHandler, NodeId};
use blitz_traits::events::{DomEvent, DomEventData as D, EventState, UiEvent};
use rquickjs::{Ctx, Object};
use std::cell::RefCell;
use std::rc::Rc;

struct JsHandler<'a, 'js> {
    ctx: Ctx<'js>,
    sh: &'a Shared,
    fault: Rc<RefCell<Option<JsFault>>>,
}

/// Does any JS care about an event of this type? One nobody listens to never enters the engine.
/// `submit` and `change` are not Blitz events: the layer makes them out of clicks, keys, blurs and inputs.
fn needs(sh: &Shared, name: &str) -> bool {
    let l = sh.listened.borrow();
    if l.contains(name) {
        return true;
    }
    match name {
        "click" | "keydown" => l.contains("submit") || (name == "keydown" && l.contains("change")),
        "input" | "focus" | "focusin" | "blur" | "focusout" => l.contains("change"),
        _ => false,
    }
}

impl EventHandler for JsHandler<'_, '_> {
    fn handle_event(&mut self, chain: &[NodeId], event: &mut DomEvent, _doc: &mut dyn Document, state: &mut EventState) {
        if self.fault.borrow().is_some() {
            return;
        }
        let name = event.name();
        // Blitz hands a custom widget (a canvas) the pointer but never makes the `click` of it: made here, from the
        // press and the release on the same canvas.
        let canvas_click = self.canvas_click(chain, event);
        if !needs(self.sh, name) && !canvas_click {
            return;
        }
        if needs(self.sh, name) {
            self.send(chain, event, name, state);
        }
        if canvas_click && needs(self.sh, "click") {
            self.send(chain, event, "click", state);
        }
    }
}

impl<'js> JsHandler<'_, 'js> {
    /// Is this the release (`mouseup`) of a press that began on the same canvas, with the main button?
    fn canvas_click(&self, chain: &[NodeId], event: &DomEvent) -> bool {
        match &event.data {
            D::PointerDown(e) if e.button == blitz_traits::events::MouseEventButton::Main => {
                self.sh.canvas_down.set(chain.first().copied().filter(|n| super::canvas::has(self.sh, *n)));
                false
            }
            D::MouseUp(e) if e.button == blitz_traits::events::MouseEventButton::Main => {
                let down = self.sh.canvas_down.take();
                down.is_some() && down == chain.first().copied()
            }
            _ => false,
        }
    }

    fn send(&self, chain: &[NodeId], event: &mut DomEvent, name: &str, state: &mut EventState) {
        let ids: Vec<f64> = chain.iter().map(|c| c.as_u64() as f64).collect();
        let props = match self.props(event) {
            Ok(p) => p,
            Err(e) => {
                *self.fault.borrow_mut() = Some(JsFault::host(format!("event {name}: {e}")));
                return;
            }
        };
        match super::call_api(&self.ctx, self.sh, "dispatch", (name, ids, props)) {
            Ok(v) => {
                let flags = v.as_int().unwrap_or(0);
                if flags & 1 != 0 {
                    state.prevent_default();
                }
                if flags & 2 != 0 {
                    state.stop_propagation();
                }
            }
            Err(e) => *self.fault.borrow_mut() = Some(e),
        }
    }

    fn props(&self, event: &DomEvent) -> rquickjs::Result<Object<'js>> {
        let p = Object::new(self.ctx.clone())?;
        p.set("bubbles", event.bubbles)?;
        p.set("cancelable", event.cancelable)?;
        p.set("trusted", true)?;
        p.set("now", self.sh.now.get())?;
        match &event.data {
            D::PointerMove(e)
            | D::PointerDown(e)
            | D::PointerUp(e)
            | D::PointerCancel(e)
            | D::PointerEnter(e)
            | D::PointerLeave(e)
            | D::PointerOver(e)
            | D::PointerOut(e)
            | D::GotPointerCapture(e)
            | D::LostPointerCapture(e)
            | D::MouseMove(e)
            | D::MouseDown(e)
            | D::MouseUp(e)
            | D::MouseEnter(e)
            | D::MouseLeave(e)
            | D::MouseOver(e)
            | D::MouseOut(e)
            | D::TouchStart(e)
            | D::TouchMove(e)
            | D::TouchEnd(e)
            | D::TouchCancel(e)
            | D::Click(e)
            | D::ContextMenu(e)
            | D::DoubleClick(e) => {
                p.set("clientX", e.coords.client_x as f64)?;
                p.set("clientY", e.coords.client_y as f64)?;
                p.set("pageX", e.coords.page_x as f64)?;
                p.set("pageY", e.coords.page_y as f64)?;
                p.set("screenX", e.coords.screen_x as f64)?;
                p.set("screenY", e.coords.screen_y as f64)?;
                p.set("offsetX", e.element.x as f64)?;
                p.set("offsetY", e.element.y as f64)?;
                p.set("button", e.button as i32)?;
                p.set("buttons", e.buttons.bits() as i32)?;
                p.set("ctrlKey", e.mods.ctrl())?;
                p.set("shiftKey", e.mods.shift())?;
                p.set("altKey", e.mods.alt())?;
                p.set("metaKey", e.mods.meta())?;
                p.set("pointerType", if e.is_mouse() { "mouse" } else if e.is_pen() { "pen" } else { "touch" })?;
                p.set("pointerId", if e.is_mouse() { 1 } else if e.is_pen() { 2 } else { 3 })?;
                p.set("isPrimary", e.is_primary)?;
                p.set("pressure", e.details.pressure)?;
            }
            D::Wheel(e) => {
                p.set("clientX", e.coords.client_x as f64)?;
                p.set("clientY", e.coords.client_y as f64)?;
                p.set("pageX", e.coords.page_x as f64)?;
                p.set("pageY", e.coords.page_y as f64)?;
                p.set("ctrlKey", e.mods.ctrl())?;
                p.set("shiftKey", e.mods.shift())?;
                p.set("altKey", e.mods.alt())?;
                p.set("metaKey", e.mods.meta())?;
                let (dx, dy, mode) = match e.delta {
                    blitz_traits::events::BlitzWheelDelta::Lines(x, y) => (x, y, 1),
                    blitz_traits::events::BlitzWheelDelta::Pixels(x, y) => (x, y, 0),
                };
                // DOM wheel deltas point the way the content goes (down is positive).
                p.set("deltaX", -dx)?;
                p.set("deltaY", -dy)?;
                p.set("deltaMode", mode)?;
            }
            D::KeyDown(k) | D::KeyUp(k) | D::KeyPress(k) => {
                p.set("key", k.key.to_string())?;
                p.set("code", format!("{:?}", k.code))?;
                p.set("repeat", k.is_auto_repeating)?;
                p.set("isComposing", k.is_composing)?;
                p.set("ctrlKey", k.modifiers.ctrl())?;
                p.set("shiftKey", k.modifiers.shift())?;
                p.set("altKey", k.modifiers.alt())?;
                p.set("metaKey", k.modifiers.meta())?;
                p.set("location", k.location as i32)?;
            }
            D::Input(i) => {
                p.set("value", i.value.clone())?;
            }
            D::Ime(i) => {
                p.set("ime", format!("{i:?}"))?;
            }
            _ => {}
        }
        Ok(p)
    }
}

/// One user event, from the host to the page.
pub(crate) fn dispatch(ctx: &Ctx<'_>, sh: &Shared, ev: UiEvent) -> Result<(), JsFault> {
    // The event's own time stamp is the host's clock too (the film's, if it is virtual).
    let t = ev.timestamp.since_origin().as_secs_f64() * 1000.0;
    if t > sh.now.get() {
        sh.now.set(t);
    }
    let fault = Rc::new(RefCell::new(None));
    {
        let mut d = sh.doc.document();
        let handler = JsHandler { ctx: ctx.clone(), sh, fault: fault.clone() };
        let mut driver = EventDriver::new(&mut d, handler);
        driver.handle_ui_event(ev);
    }
    sh.dirty.set(true);
    if let Some(f) = fault.borrow_mut().take() {
        return Err(f);
    }
    super::natives::finish_task(ctx, sh)
}

/// Deliver the events the document queued by itself (focus changes, `input` after a checkbox, resize…).
pub fn flush_pending(ctx: &Ctx<'_>, b: &super::Bindings) -> Result<(), JsFault> {
    flush(ctx, &b.sh)
}

pub(crate) fn flush(ctx: &Ctx<'_>, sh: &Shared) -> Result<(), JsFault> {
    if !sh.doc.borrow().has_pending_events() {
        return Ok(());
    }
    let fault = Rc::new(RefCell::new(None));
    {
        let mut d = sh.doc.document();
        let handler = JsHandler { ctx: ctx.clone(), sh, fault: fault.clone() };
        let mut driver = EventDriver::new(&mut d, handler);
        driver.flush_pending_events();
    }
    sh.dirty.set(true);
    match fault.borrow_mut().take() {
        Some(f) => Err(f),
        None => Ok(()),
    }
}
