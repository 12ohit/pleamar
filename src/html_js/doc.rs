//! How JavaScript gets at the Blitz document, with no `unsafe`.
//!
//! The document lives in the view's thread, in an `Rc<RefCell<BaseDocument>>`. Blitz itself takes that shape as a
//! `Document` (`impl Document for Rc<RefCell<BaseDocument>>`): its event driver borrows the document only for
//! the moments it needs to, and hands the handler the *handle*, not a borrow. So a listener that runs inside a
//! dispatched event may call into the document through the same handle, and the borrow checker's work is done at
//! run time, one short `with` at a time.
//!
//! The rule for whoever uses it: never keep a `with` open across a call into JavaScript, and never call into
//! JavaScript from inside one. `with` panics (with a message that says so) if it is re-entered; `try_with` says
//! `None` instead, for the places where that may happen on purpose.

use blitz_dom::BaseDocument;
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone)]
pub struct DocHandle(Rc<RefCell<BaseDocument>>);

impl DocHandle {
    pub fn new(doc: BaseDocument) -> DocHandle {
        DocHandle(Rc::new(RefCell::new(doc)))
    }

    /// The document, for as long as `f` runs.
    pub fn with<R>(&self, f: impl FnOnce(&mut BaseDocument) -> R) -> R {
        match self.0.try_borrow_mut() {
            Ok(mut d) => f(&mut d),
            Err(_) => panic!("the document was used again while it was in use: a `DocHandle::with` was open across a call into JavaScript"),
        }
    }

    /// The same, or `None` if the document is in use right now.
    pub fn try_with<R>(&self, f: impl FnOnce(&mut BaseDocument) -> R) -> Option<R> {
        self.0.try_borrow_mut().ok().map(|mut d| f(&mut d))
    }

    /// The document for a native call of the DOM layer: a guard that must not be kept across a call into JavaScript
    /// (it panics, with a message that says so, if the document is already in use).
    pub fn borrow(&self) -> std::cell::Ref<'_, BaseDocument> {
        self.0.try_borrow().unwrap_or_else(|_| panic!("the document was read while it was in use: a `DocHandle` guard was open across a call into JavaScript"))
    }

    /// The same, to change it.
    pub fn borrow_mut(&self) -> std::cell::RefMut<'_, BaseDocument> {
        self.0.try_borrow_mut().unwrap_or_else(|_| panic!("the document was used again while it was in use: a `DocHandle` guard was open across a call into JavaScript"))
    }

    /// The document as Blitz's event driver takes it (`EventDriver::new(&mut handle.document(), handler)`): a
    /// clone of the handle, which is a `Document` that borrows only while Blitz works on it.
    pub fn document(&self) -> Rc<RefCell<BaseDocument>> {
        self.0.clone()
    }
}
