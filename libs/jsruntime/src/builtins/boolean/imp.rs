//$id boolean
//$class Boolean
//$inherits object

use jsgc::HandleMut;

use crate::Error;
use crate::Runtime;
use crate::types::CallContext;
use crate::types::Object;
use crate::types::Value;
use crate::types::Value2;

use super::logger;

//#sec-boolean-constructor-boolean-value constructor
pub fn constructor<X>(runtime: &mut Runtime<X>, cc: &mut CallContext) -> Result<Value, Error> {
    logger::debug!(event = "boolean_constructor");

    let value = cc.arg(0).to_boolean();
    if cc.new_target().is_object() {
        let new_target = cc.new_target().as_object();
        let proto = runtime
            .get_prototype_from_constructor(new_target, runtime.builtins.boolean_prototype)?;
        let mut obj = runtime.create_object();
        obj.set_prototype(proto);
        obj.set_boolean(value);
        Ok(obj.into())
    } else {
        Ok(value.into())
    }
}

//#sec-boolean.prototype.tostring prototype.function
pub fn boolean_prototype_to_string<X>(
    _runtime: &mut Runtime<X>,
    cc: &mut CallContext,
) -> Result<Value, Error> {
    logger::debug!(event = "boolean_prototype_to_string");
    let value = this_boolean_value(cc.this())?;
    if value {
        Ok(Value::String(const_string_handle!("true")))
    } else {
        Ok(Value::String(const_string_handle!("false")))
    }
}

fn this_boolean_value(value: Value2) -> Result<bool, Error> {
    debug_assert!(value.is_valid());
    if value == Value2::FALSE {
        return Ok(false);
    }
    if value == Value2::TRUE {
        return Ok(true);
    }
    if value.is_object() {
        let object = value.as_object();
        if object.is_boolean() {
            return Ok(object.boolean());
        }
    }
    type_error!()
}

// helpers

impl<X> Runtime<X> {
    pub(crate) fn create_boolean_object(&mut self, value: bool) -> HandleMut<Object> {
        let mut obj = self.create_object();
        obj.set_prototype(self.builtins.boolean_prototype);
        obj.set_boolean(value);
        obj
    }
}
