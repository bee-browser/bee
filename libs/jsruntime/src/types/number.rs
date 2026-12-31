use super::Value2 as Value;
use crate::Error;

// TODO: pub const MIN_SAFE_INTEGER: f64 = -((1i64 << 53) - 1) as f64;
pub const MAX_SAFE_INTEGER: f64 = ((1i64 << 53) - 1) as f64;

// 7.1.4 ToNumber ( argument )
pub fn to_number(value: Value) -> Result<f64, Error> {
    match value {
        Value::NONE => unreachable!(),
        Value::UNDEFINED => Ok(f64::NAN),
        Value::NULL => Ok(0.0),
        Value::FALSE => Ok(0.0),
        Value::TRUE => Ok(1.0),
        _ if value.is_string() => Ok(f64::NAN), // TODO(feat): 7.1.4.1.1 StringToNumber ( str )
        _ if value.is_object() => Ok(f64::NAN), // TODO(feat): 7.1.1 ToPrimitive()
        _ => {
            debug_assert!(value.is_number());
            Ok(value.as_f64())
        }
    }
}

// 7.1.9 ToUint16 ( argument )
pub fn to_uint16(value: Value) -> Result<u16, Error> {
    let num = to_number(value)?;
    if num.is_infinite() || num == 0.0 {
        return Ok(0);
    }
    Ok(num as u16)
}
