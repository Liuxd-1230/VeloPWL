//! Request-local cancellation inherited explicitly by Rayon workers.
use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

#[derive(Clone, Default)]
pub struct Token(Arc<AtomicBool>);

thread_local! {
    static CURRENT: RefCell<Option<Token>> = const { RefCell::new(None) };
}

pub struct Scope(Option<Token>);
impl Drop for Scope {
    fn drop(&mut self) {
        CURRENT.set(self.0.take());
    }
}

impl Token {
    pub fn current() -> Option<Self> {
        CURRENT.with_borrow(Clone::clone)
    }
    pub fn enter(&self) -> Scope {
        Scope(CURRENT.replace(Some(self.clone())))
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    pub fn cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

#[test]
fn nested_cancellation_is_isolated() {
    let outer = Token::default();
    let _guard = outer.enter();
    {
        let inner = Token::default();
        let _child = inner.enter();
        inner.cancel();
        assert!(Token::current().unwrap().cancelled());
    }
    assert!(!Token::current().unwrap().cancelled());
}
