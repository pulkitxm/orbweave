pub(crate) struct Settle<T> {
    complete: Option<Box<dyn FnOnce(T)>>,
    fallback: Option<T>,
}

impl<T> Settle<T> {
    pub(crate) fn new(complete: impl FnOnce(T) + 'static, fallback: T) -> Self {
        Self { complete: Some(Box::new(complete)), fallback: Some(fallback) }
    }

    pub(crate) fn finish(mut self, value: T) {
        if let Some(complete) = self.complete.take() {
            complete(value);
        }
    }
}

impl<T> Drop for Settle<T> {
    fn drop(&mut self) {
        if let (Some(complete), Some(fallback)) = (self.complete.take(), self.fallback.take()) {
            complete(fallback);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Settle;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn recorder() -> (Rc<RefCell<Vec<u8>>>, impl FnOnce(u8) + 'static) {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let sink = Rc::clone(&seen);
        (seen, move |value| sink.borrow_mut().push(value))
    }

    #[test]
    fn finish_delivers_the_value_once() {
        let (seen, complete) = recorder();
        Settle::new(complete, 0).finish(7);
        assert_eq!(*seen.borrow(), vec![7]);
    }

    #[test]
    fn dropping_delivers_the_fallback() {
        let (seen, complete) = recorder();
        drop(Settle::new(complete, 3));
        assert_eq!(*seen.borrow(), vec![3]);
    }
}
