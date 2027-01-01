//$id function
//$class Function
//$inherits object

use jsgc::HandleMut;
use jsparser::Symbol;

use crate::Error;
use crate::LambdaId;
use crate::Runtime;
use crate::types::CallContext;
use crate::types::Closure;
use crate::types::Object;
use crate::types::Status;
use crate::types::Value2 as Value;

use super::logger;

macro_rules! catch {
    ($result:expr; $runtime:expr, $cc:expr) => {
        match $result {
            Ok(v) => v,
            Err(err) => return $cc.throws($runtime.create_exception(err)),
        }
    };
}

//#sec-function-p1-p2-pn-body constructor
pub fn constructor<X>(_runtime: &mut Runtime<X>, _cc: &mut CallContext) -> Result<Value, Error> {
    logger::debug!(event = "function");
    runtime_todo!("TODO: Function constructor")
}

//#sec-function.prototype.apply prototype.function { "no_adapter": true }
pub fn function_prototype_apply<X>(runtime: &mut Runtime<X>, cc: &mut CallContext) -> Status {
    logger::debug!(event = "function_prototype_apply");
    let func = catch!(runtime.this_func(cc.this()); runtime, cc);
    let this = cc.arg(0);
    let result = match cc.arg(1) {
        Value::NONE => unreachable!(),
        Value::UNDEFINED | Value::NULL => {
            // TODO: PrepareForTailCall()
            runtime.call(cc, func, this, &[])
        }
        args => {
            let args = catch!(runtime.create_vec_from_array_like(args); runtime, cc);
            // TODO: PrepareForTailCall()
            runtime.call(cc, func, this, &args)
        }
    };
    cc.handle_result(result)
}

//#sec-function.prototype.bind prototype.function
pub fn function_prototype_bind<X>(
    runtime: &mut Runtime<X>,
    cc: &mut CallContext,
) -> Result<Value, Error> {
    logger::debug!(event = "function_prototype_bind");
    let target = runtime.this_func(cc.this())?;
    let this = cc.arg(0);
    let args = if cc.args().len() > 1 {
        &cc.args()[1..]
    } else {
        &[]
    };
    let bound_func = runtime.bound_function_create(target, this, args)?;
    let length = match target.get_own_property(&Symbol::LENGTH.into()) {
        Some(prop) => {
            let target_length = runtime.value_to_length(prop.value())?;
            if target_length > args.len() as u64 {
                target_length - args.len() as u64
            } else {
                0
            }
        }
        None => 0,
    };
    debug_assert!(length <= u16::MAX as u64);
    runtime.set_function_length(bound_func, length as u16);
    let target_name = target
        .get_value(&Symbol::NAME.into())
        .unwrap_or(Value::UNDEFINED);
    if target_name.is_string() {
        runtime.set_function_name(bound_func, target_name.as_string());
    }
    Ok(bound_func.into())
}

//#sec-function.prototype.call prototype.function { "no_adapter": true }
pub fn function_prototype_call<X>(runtime: &mut Runtime<X>, cc: &mut CallContext) -> Status {
    logger::debug!(event = "function_prototype_call");
    let func = catch!(runtime.this_func(cc.this()); runtime, cc);
    let this = cc.arg(0);
    let args = if cc.args().len() > 1 {
        &cc.args()[1..]
    } else {
        &[]
    };
    // TODO: PrepareForTailCall()
    let result = runtime.call(cc, func, this, args);
    cc.handle_result(result)
}

//#sec-function.prototype.tostring prototype.function
pub fn function_prototype_to_string<X>(
    _runtime: &mut Runtime<X>,
    _cc: &mut CallContext,
) -> Result<Value, Error> {
    logger::debug!(event = "function_prototype_to_string");
    runtime_todo!("TODO: Function.prototype.toString()")
}

impl<X> Runtime<X> {
    fn this_func(&mut self, this: Value) -> Result<HandleMut<Object>, Error> {
        debug_assert!(this.is_valid());
        if this.is_callable() {
            Ok(this.as_object())
        } else {
            type_error!()
        }
    }

    // #sec-boundfunctioncreate
    fn bound_function_create(
        &mut self,
        func: HandleMut<Object>,
        this: Value,
        args: &[Value],
    ) -> Result<HandleMut<Object>, Error> {
        extern "C" fn bound_function<X>(runtime: &mut Runtime<X>, cc: &mut CallContext) -> Status {
            let closure = cc.closure();
            let (func, this, mut args) = closure.get_bound_function_params();
            args.extend_from_slice(cc.args());
            let result = if cc.new_target().is_object() {
                runtime.construct(func, cc.new_target().as_object(), cc)
            } else {
                runtime.call(cc, func, this, &args)
            };
            cc.handle_result(result)
        }

        let prototype = func.prototype();
        let mut obj = self.create_object();
        if let Some(prototype) = prototype {
            obj.set_prototype(prototype);
        }

        let num_captures = 2 + args.len() as u16;
        let mut closure = self.create_closure(bound_function::<X>, LambdaId::HOST, num_captures);

        {
            let mut func = crate::Value::from(func);
            let mut capture = self.create_capture(&mut func as *mut crate::Value);
            capture.escape();
            closure.put_capture(0, capture);
        }

        {
            let mut this = crate::Value::from(this);
            let mut capture = self.create_capture(&mut this as *mut crate::Value);
            capture.escape();
            closure.put_capture(1, capture);
        }

        for (i, arg) in args.iter().cloned().enumerate() {
            let mut arg = crate::Value::from(arg);
            let mut capture = self.create_capture(&mut arg as *mut crate::Value);
            capture.escape();
            closure.put_capture(2 + i, capture);
        }

        obj.set_closure(closure);

        if func.is_constructor() {
            obj.set_constructor();
        }
        if func.is_class_constructor() {
            obj.set_class_constructor();
        }

        Ok(obj)
    }
}

impl Closure {
    fn get_bound_function_params(&self) -> (HandleMut<Object>, Value, Vec<Value>) {
        let captures = self.captures();
        debug_assert!(captures.len() >= 2);
        let func: Value = captures
            .first()
            .expect("[[BoundTargetFunction]]")
            .value()
            .clone()
            .into();
        debug_assert!(func.is_object());
        let func = func.as_object();
        let this: Value = captures
            .get(1)
            .expect("[[BoundThis]]")
            .value()
            .clone()
            .into();
        let args: Vec<Value> = captures[2..]
            .iter()
            .map(|capture| capture.value().clone().into())
            .collect();
        (func, this, args)
    }
}
