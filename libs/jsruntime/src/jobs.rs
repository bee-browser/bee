use std::collections::VecDeque;

use jsgc::HandleMut;

use crate::LambdaId;
use crate::Runtime;
use crate::logger;
use crate::semantics::ThisBinding;
use crate::types::CallContext;
use crate::types::Coroutine;
use crate::types::Lambda;
use crate::types::Object;
use crate::types::Promise;
use crate::types::Status;
use crate::types::Value;
use crate::types::Value2;

impl<X> Runtime<X> {
    /// Perform all jobs.
    pub fn process_jobs(&mut self) {
        while let Some(msg) = self.job_runner.next_msg() {
            self.handle_message(msg);
        }
    }

    fn handle_message(&mut self, msg: Message) {
        logger::debug!(event = "handle_message", ?msg);
        match msg {
            Message::PromiseResolved { object, result } => {
                self.process_promise(object, result, Value2::NONE)
            }
            Message::PromiseRejected { object, error } => {
                self.process_promise(object, Value2::NONE, error)
            }
        }
    }

    // promise

    pub fn process_promise(&mut self, object: HandleMut<Object>, result: Value2, error: Value2) {
        logger::debug!(event = "process_promise", ?object, ?result, ?error);
        debug_assert!(self.is_promise_object(object));
        let promise = object.promise();
        let coroutine = promise.coroutine();
        match self.resume(coroutine, object, result, error) {
            (Status::Normal, result) => self.job_runner.resolve_promise(promise, result),
            (Status::Exception, error) => self.job_runner.reject_promise(promise, error),
            (Status::Suspend, _) => (),
        }
    }

    fn resume(
        &mut self,
        coroutine: HandleMut<Coroutine>,
        object: HandleMut<Object>,
        result: Value2,
        error: Value2,
    ) -> (Status, Value2) {
        logger::debug!(event = "resume", ?coroutine, ?object, ?result, ?error);
        let lambda_id = coroutine.closure.lambda_id;
        let this = if lambda_id == LambdaId::HOST {
            Value2::UNDEFINED
        } else {
            let func = self.get_function_by_lambda_id(lambda_id);
            // `this` in the ramp function may has been captured if it is used in the async
            // function body.  See semantics::Analyzer::start_coroutine_body().
            if matches!(func.this_binding, ThisBinding::Capture) {
                // The capture of `this` has always been stored at the first element of
                // `coroutine.closure.captures()`.
                debug_assert!(!coroutine.closure.captures().is_empty());
                coroutine
                    .closure
                    .captures()
                    .first()
                    .unwrap()
                    .value()
                    .clone()
                    .into()
            } else {
                Value2::UNDEFINED
            }
        };
        let args = [object.into(), result.into(), error.into()];
        let mut cc = CallContext::new_for_promise(coroutine, this.into(), &args);
        let mut retv = Value::None;
        let lambda = Lambda::from(coroutine.closure.lambda);
        let status = lambda(self, &mut cc, &mut retv);
        (status, retv.into())
    }

    pub fn emit_promise_resolved(&mut self, object: HandleMut<Object>, result: Value2) {
        debug_assert!(self.is_promise_object(object));
        if result.is_object() && self.is_promise_object(result.as_object()) {
            self.job_runner.await_promise(result.as_object(), object);
        } else {
            self.job_runner.emit_promise_resolved(object, result);
        }
    }

    pub fn emit_promise_rejected(&mut self, promise: HandleMut<Object>, error: Value2) {
        debug_assert!(self.is_promise_object(promise));
        self.job_runner.emit_promise_rejected(promise, error);
    }
}

#[derive(Default)]
pub struct JobRunner {
    messages: VecDeque<Message>,
}

impl JobRunner {
    // promises

    fn await_promise(&mut self, object: HandleMut<Object>, awaiting: HandleMut<Object>) {
        logger::debug!(event = "await_promise", ?object, ?awaiting);
        match object.promise().do_await(awaiting) {
            Some(Ok(result)) => self.emit_promise_resolved(awaiting, result),
            Some(Err(error)) => self.emit_promise_rejected(awaiting, error),
            None => (),
        }
    }

    fn emit_promise_resolved(&mut self, object: HandleMut<Object>, result: Value2) {
        logger::debug!(event = "emit_promise_resolved", ?object, ?result);
        self.messages
            .push_back(Message::PromiseResolved { object, result });
    }

    fn emit_promise_rejected(&mut self, object: HandleMut<Object>, error: Value2) {
        logger::debug!(event = "emit_promise_rejected", ?object, ?error);
        self.messages
            .push_back(Message::PromiseRejected { object, error });
    }

    fn next_msg(&mut self) -> Option<Message> {
        self.messages.pop_front()
    }

    fn resolve_promise(&mut self, mut promise: HandleMut<Promise>, result: Value2) {
        logger::debug!(event = "resolve_promise", ?promise, ?result);
        if let Some(awaiting) = promise.resolve(result) {
            self.emit_promise_resolved(awaiting, result);
        }
    }

    fn reject_promise(&mut self, mut promise: HandleMut<Promise>, error: Value2) {
        logger::debug!(event = "reject_promise", ?promise, ?error);
        if let Some(awaiting) = promise.reject(error) {
            self.emit_promise_rejected(awaiting, error);
        }
    }

    pub(crate) fn collect_gc_roots(&self, roots: &mut Vec<usize>) {
        for msg in self.messages.iter() {
            match msg {
                Message::PromiseResolved { object, result } => {
                    roots.push(object.as_addr());
                    result.collect_gc_root(roots);
                }
                Message::PromiseRejected { object, error } => {
                    roots.push(object.as_addr());
                    error.collect_gc_root(roots);
                }
            }
        }
    }
}

// messages

#[derive(Debug)]
enum Message {
    PromiseResolved {
        object: HandleMut<Object>,
        result: Value2,
    },
    PromiseRejected {
        object: HandleMut<Object>,
        error: Value2,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BasicRuntime;
    use crate::lambda::LambdaId;

    #[test]
    fn test_collect_gc_roots() {
        let mut runtime = BasicRuntime::new();

        extern "C" fn dummy(_: &mut BasicRuntime, _: &mut CallContext, retv: &mut Value) -> Status {
            *retv = Value::Undefined;
            Status::Normal
        }

        macro_rules! resolved {
            ($value:expr) => {
                let closure = runtime.create_closure(dummy, LambdaId::HOST, 0);
                let coroutine = runtime.create_coroutine(closure, 0, 0, 0);
                let promise = runtime.create_promise(coroutine);
                let mut object = runtime.create_object();
                object.set_prototype(runtime.builtins.promise_prototype);
                object.set_promise(promise);
                runtime.emit_promise_resolved(object, $value.into());
            };
        }

        macro_rules! rejected {
            ($value:expr) => {
                let closure = runtime.create_closure(dummy, LambdaId::HOST, 0);
                let coroutine = runtime.create_coroutine(closure, 0, 0, 0);
                let promise = runtime.create_promise(coroutine);
                let mut object = runtime.create_object();
                object.set_prototype(runtime.builtins.promise_prototype);
                object.set_promise(promise);
                runtime.emit_promise_rejected(object, $value.into());
            };
        }

        let object = runtime.create_object();

        resolved!(Value2::UNDEFINED);
        resolved!(const_string_handle!("resolved"));
        resolved!(object);

        rejected!(Value2::UNDEFINED);
        rejected!(const_string_handle!("rejected"));
        rejected!(object);

        let mut roots = vec![];
        runtime.job_runner.collect_gc_roots(&mut roots);
        assert_eq!(roots.len(), 10);
    }
}
