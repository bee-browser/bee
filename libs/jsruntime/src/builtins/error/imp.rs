//$id error
//$class Error
//$inherits object

use jsgc::Handle;
use jsgc::HandleMut;
use jsparser::Symbol;

use crate::Error;
use crate::Runtime;
use crate::types::CallContext;
use crate::types::Object;
use crate::types::Property;
use crate::types::String;
use crate::types::Value;
use crate::types::Value2;

use super::logger;

//#sec-error-message constructor
pub fn constructor<X>(runtime: &mut Runtime<X>, cc: &mut CallContext) -> Result<Value, Error> {
    logger::debug!(event = "error_constructor");

    let new_target = if let Value::Object(new_target) = cc.new_target() {
        *new_target
    } else {
        cc.func().unwrap()
    };

    let mut object =
        runtime.ordinary_create_from_constructor(new_target, runtime.builtins.error_constructor)?;

    object.set_error();

    let message = cc.arg(0).clone().into();
    if message != Value2::UNDEFINED {
        let msg = runtime.value_to_string(message)?;
        // TODO: error handling
        let _ = object.define_own_property(Symbol::MESSAGE.into(), Property::data_wxc(msg.into()));
    }

    let options = Value2::from(cc.arg(1).clone());
    if options.is_object() {
        let options = options.as_object();
        let key = Symbol::CAUSE.into();
        if let Some(value) = options.get_value(&key) {
            // TODO: error handling
            let _ = object.define_own_property(key, Property::data_wxc(value));
        }
    }

    Ok(Value::Object(object))
}

//#sec-error.iserror constructor.function
pub fn error_is_error<X>(_runtime: &mut Runtime<X>, cc: &mut CallContext) -> Result<Value, Error> {
    logger::debug!(event = "error_is_error");
    match cc.args().first() {
        Some(Value::Object(value)) => Ok(Value::Boolean(value.is_error())),
        _ => Ok(Value::Boolean(false)),
    }
}

//#sec-error.prototype.message prototype.property
pub fn error_prototype_message<X>(_runtime: &mut Runtime<X>, mut prototype: HandleMut<Object>) {
    let _ = prototype.define_own_property(
        Symbol::MESSAGE.into(),
        Property::data_xxx(crate::types::string::EMPTY.into()),
    );
}

//#sec-error.prototype.name prototype.property
pub fn error_prototype_name<X>(_runtime: &mut Runtime<X>, mut prototype: HandleMut<Object>) {
    let _ = prototype.define_own_property(
        Symbol::NAME.into(),
        Property::data_xxx(crate::types::string::EMPTY.into()),
    );
}

//#sec-error.prototype.tostring prototype.function
pub fn error_prototype_to_string<X>(
    runtime: &mut Runtime<X>,
    cc: &mut CallContext,
) -> Result<Value, Error> {
    logger::debug!(event = "error_prototype_to_string");
    let object = match cc.this().clone().into() {
        Value2::NONE => unreachable!(),
        this if this.is_object() => this.as_object(),
        _ => return type_error!(),
    };

    let name = match object.get_value(&Symbol::NAME.into()) {
        None | Some(Value2::UNDEFINED) => NAME,
        Some(value) => runtime.value_to_string(value)?,
    };

    let message = match object.get_value(&Symbol::MESSAGE.into()) {
        None | Some(Value2::UNDEFINED) => crate::types::string::EMPTY,
        Some(value) => runtime.value_to_string(value)?,
    };

    let result = if name.is_empty() {
        message
    } else if message.is_empty() {
        name
    } else {
        let result = runtime.concat_strings(const_string_handle!(&[0x003A, 0x0020]), message);
        runtime.concat_strings(name, result)
    };

    Ok(Value::String(result))
}

const NAME: Handle<String> = const_string_handle!(jsparser::symbol::builtin::names::ERROR);
