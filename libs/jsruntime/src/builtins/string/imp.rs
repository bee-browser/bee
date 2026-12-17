//$id string
//$class String
//$inherits object

use jsgc::Handle;
use jsparser::Symbol;

use crate::Error;
use crate::Runtime;
use crate::builtins::require_object_coercible;
use crate::types::CallContext;
use crate::types::Property;
use crate::types::String;
use crate::types::Value;
use crate::types::Value2;
use crate::types::string::EMPTY;
use crate::types::string::SPACE;

use super::logger;

//#sec-string-constructor-string-value constructor
pub fn constructor<X>(runtime: &mut Runtime<X>, cc: &mut CallContext) -> Result<Value, Error> {
    logger::debug!(event = "string_constructor");

    let string = if cc.args().is_empty() {
        const_string_handle!()
    } else {
        // TODO(feat): context.new_target().is_some() &&
        // context.args().first().unwrap().is_symbol()
        runtime.value_to_string(cc.arg(0).clone().into())?
    };
    if let Value::Object(new_target) = cc.new_target() {
        let proto = runtime
            .get_prototype_from_constructor(*new_target, runtime.builtins.string_prototype)?;
        // TODO(feat): 10.4.3.4 StringCreate
        let mut object = runtime.create_object();
        object.set_prototype(proto);
        let length = string.len();
        object.set_string(string);
        // TODO: check the result
        let result = object.define_own_property(
            Symbol::LENGTH.into(),
            Property::data_xxc(Value::Number(length as f64)),
        );
        debug_assert!(matches!(result, Ok(true)));
        Ok(Value::Object(object))
    } else {
        Ok(Value::String(string))
    }
}

//#sec-string.fromcharcode constructor.function
pub fn string_from_char_code<X>(
    runtime: &mut Runtime<X>,
    cc: &mut CallContext,
) -> Result<Value, Error> {
    logger::debug!(event = "string_from_char_code");
    let mut utf16 = vec![];
    for arg in cc.args().iter() {
        let code_unit = crate::types::number::to_uint16(arg)?;
        utf16.push(code_unit);
    }
    let string = runtime.create_string(&utf16);
    Ok(Value::String(string))
}

//#sec-string.fromcodepoint constructor.function
pub fn string_from_code_point<X>(
    runtime: &mut Runtime<X>,
    cc: &mut CallContext,
) -> Result<Value, Error> {
    logger::debug!(event = "string_from_code_point");
    let mut buf = [0; 2];
    let mut utf16 = vec![];
    for arg in cc.args().iter() {
        let num = crate::types::number::to_number(arg)?;
        if num.is_infinite() || num.is_nan() || num.fract() != 0.0 {
            return range_error!();
        }
        let cp = num as i64;
        if !(0..=0x10FFFF).contains(&cp) {
            return range_error!();
        }
        utf16.extend_from_slice(encode_code_point(cp, &mut buf));
    }
    let string = runtime.create_string(&utf16);
    Ok(Value::String(string))
}

// 11.1.1 Static Semantics: UTF16EncodeCodePoint ( cp )
fn encode_code_point(cp: i64, buf: &mut [u16; 2]) -> &[u16] {
    debug_assert!((0..=0x10FFFF).contains(&cp));
    if cp <= 0xFFFF {
        buf[0] = cp as u16;
        &buf[0..1]
    } else {
        let v = (cp - 0x10000) as u16;
        buf[0] = (v >> 10) + 0xD800;
        buf[1] = (v & 0x03FF) + 0xDC00;
        buf.as_slice()
    }
}

//#sec-string.prototype.at prototype.function
pub fn string_prototype_at<X>(
    runtime: &mut Runtime<X>,
    cc: &mut CallContext,
) -> Result<Value, Error> {
    logger::debug!(event = "string_prototype_at");
    let o = cc.this().clone().into();
    require_object_coercible(o)?;
    let s = runtime.value_to_string(o)?;
    let len = s.len() as f64;
    let index = cc.args().first().unwrap_or(&Value::Undefined);
    let relative_index = runtime.value_to_integer_or_infinity(index)?;
    let k = if relative_index >= 0.0 {
        relative_index
    } else {
        len + relative_index
    };
    if k < 0.0 || k >= len {
        return Ok(Value::Undefined);
    }
    // TODO(perf): memory inefficient
    let code_unit = s.at(k as u32);
    let string = runtime.create_string(code_unit.as_slice());
    Ok(Value::String(string))
}

//#sec-string.prototype.charat prototype.function
pub fn string_prototype_char_at<X>(
    runtime: &mut Runtime<X>,
    cc: &mut CallContext,
) -> Result<Value, Error> {
    logger::debug!(event = "string_prototype_char_at");
    let o = cc.this().clone().into();
    require_object_coercible(o)?;
    let s = runtime.value_to_string(o)?;
    let pos = cc.args().first().unwrap_or(&Value::Undefined);
    let position = runtime.value_to_integer_or_infinity(pos)?;
    let size = s.len() as f64;
    if position < 0.0 || position >= size {
        return Ok(Value::String(EMPTY));
    }
    // TODO(perf): memory inefficient
    let code_unit = s.at(position as u32);
    let string = runtime.create_string(code_unit.as_slice());
    Ok(Value::String(string))
}

//#sec-string.prototype.charcodeat prototype.function
pub fn string_prototype_char_code_at<X>(
    runtime: &mut Runtime<X>,
    cc: &mut CallContext,
) -> Result<Value, Error> {
    logger::debug!(event = "string_prototype_char_code_at");
    let o = cc.this().clone().into();
    require_object_coercible(o)?;
    let s = runtime.value_to_string(o)?;
    let pos = cc.args().first().unwrap_or(&Value::Undefined);
    let position = runtime.value_to_integer_or_infinity(pos)?;
    let size = s.len() as f64;
    if position < 0.0 || position >= size {
        return Ok(Value::Number(f64::NAN));
    }
    let code_unit = s.at(position as u32).unwrap();
    Ok(Value::Number(code_unit as f64))
}

//#sec-string.prototype.codepointat prototype.function
pub fn string_prototype_code_point_at<X>(
    runtime: &mut Runtime<X>,
    cc: &mut CallContext,
) -> Result<Value, Error> {
    logger::debug!(event = "string_prototype_code_point_at");
    let o = cc.this().clone().into();
    require_object_coercible(o)?;
    let s = runtime.value_to_string(o)?;
    let pos = cc.args().first().unwrap_or(&Value::Undefined);
    let position = runtime.value_to_integer_or_infinity(pos)?;
    let size = s.len() as f64;
    if position < 0.0 || position >= size {
        return Ok(Value::Undefined);
    }
    let result = s.code_point_at(position as u32);
    Ok(Value::Number(result.code_point as f64))
}

//#sec-string.prototype.concat prototype.function
pub fn string_prototype_concat<X>(
    runtime: &mut Runtime<X>,
    cc: &mut CallContext,
) -> Result<Value, Error> {
    logger::debug!(event = "string_prototype_concat");
    let mut s = None;
    // TODO(refactor): process in the reverse order
    for arg in cc.args().iter().rev() {
        let r = runtime.value_to_string(arg.clone().into())?;
        s = if let Some(s) = s {
            Some(runtime.concat_strings(r, s))
        } else {
            Some(r)
        };
    }
    let o = cc.this().clone().into();
    require_object_coercible(o)?;
    let r = runtime.value_to_string(o)?;
    let s = if let Some(s) = s {
        runtime.concat_strings(r, s)
    } else {
        r
    };
    Ok(Value::String(s))
}

//#sec-string.prototype.endswith prototype.function
pub fn string_prototype_ends_with<X>(
    runtime: &mut Runtime<X>,
    cc: &mut CallContext,
) -> Result<Value, Error> {
    logger::debug!(event = "string_prototype_ends_with");

    let o = cc.this().clone().into();
    require_object_coercible(o)?;
    let s = runtime.value_to_string(o)?;

    let args = cc.args();

    let search_str = args.first().unwrap_or(&Value::Undefined).clone().into();
    // TODO(feat): RegExp
    let search_str = runtime.value_to_string(search_str)?;

    let len = s.len() as f64;

    let pos = if let Some(end_position) = args.get(1) {
        runtime.value_to_integer_or_infinity(end_position)?
    } else {
        len
    };

    let end = pos.clamp(0.0, len) as i64;

    let search_len = search_str.len() as i64;
    if search_len == 0 {
        return Ok(Value::Boolean(true));
    }

    let start = end - search_len;
    if start < 0 {
        return Ok(Value::Boolean(false));
    }

    // TODO(perf): inefficient
    let substring = s
        .code_units()
        .skip(start as usize)
        .take(search_len as usize);
    Ok(Value::Boolean(substring.eq(search_str.code_units())))
}

//#sec-string.prototype.includes prototype.function
pub fn string_prototype_includes<X>(
    runtime: &mut Runtime<X>,
    cc: &mut CallContext,
) -> Result<Value, Error> {
    logger::debug!(event = "string_prototype_includes");

    let o = cc.this().clone().into();
    require_object_coercible(o)?;
    let s = runtime.value_to_string(o)?;

    let args = cc.args();

    let search_str = args.first().unwrap_or(&Value::Undefined).clone().into();
    // TODO(feat): RegExp
    let search_str = runtime.value_to_string(search_str)?;

    let position = args.get(1).unwrap_or(&Value::Undefined);
    let pos = runtime.value_to_integer_or_infinity(position)?;

    let len = s.len() as f64;

    let start = pos.clamp(0.0, len) as u32;
    let result = s.index_of(search_str, start).is_some();
    Ok(Value::Boolean(result))
}

//#sec-string.prototype.indexof prototype.function
pub fn string_prototype_index_of<X>(
    runtime: &mut Runtime<X>,
    cc: &mut CallContext,
) -> Result<Value, Error> {
    logger::debug!(event = "string_prototype_index_of");

    let o = cc.this().clone().into();
    require_object_coercible(o)?;
    let s = runtime.value_to_string(o)?;

    let args = cc.args();

    let search_str = args.first().unwrap_or(&Value::Undefined).clone().into();
    let search_str = runtime.value_to_string(search_str)?;

    let position = args.get(1).unwrap_or(&Value::Undefined);
    let pos = runtime.value_to_integer_or_infinity(position)?;

    let len = s.len() as f64;

    let start = pos.clamp(0.0, len) as u32;
    let index = s.index_of(search_str, start).map_or(-1.0, |i| i as f64);
    Ok(Value::Number(index))
}

//#sec-string.prototype.iswellformed prototype.function
pub fn string_prototype_is_well_formed<X>(
    runtime: &mut Runtime<X>,
    cc: &mut CallContext,
) -> Result<Value, Error> {
    logger::debug!(event = "string_prototype_is_well_formed");

    let o = cc.this().clone().into();
    require_object_coercible(o)?;
    let s = runtime.value_to_string(o)?;

    Ok(Value::Boolean(s.is_well_formed()))
}

//#sec-string.prototype.lastindexof prototype.function
pub fn string_prototype_last_index_of<X>(
    runtime: &mut Runtime<X>,
    cc: &mut CallContext,
) -> Result<Value, Error> {
    logger::debug!(event = "string_prototype_last_index_of");

    let o = cc.this().clone().into();
    require_object_coercible(o)?;
    let s = runtime.value_to_string(o)?;

    let args = cc.args();

    let search_str = args.first().unwrap_or(&Value::Undefined).clone().into();
    let search_str = runtime.value_to_string(search_str)?;

    let position = args.get(1).unwrap_or(&Value::Undefined);
    let num_pos = runtime.value_to_number(position)?;
    let pos = if num_pos.is_nan() {
        f64::INFINITY
    } else {
        runtime.value_to_integer_or_infinity(&Value::Number(num_pos))?
    };

    let len = s.len() as f64;
    let search_len = search_str.len() as f64;

    if len < search_len {
        return Ok(Value::Number(-1.0));
    }

    let start = pos.clamp(0.0, len - search_len) as u32;
    let index = s
        .last_index_of(search_str, start)
        .map_or(-1.0, |i| i as f64);
    Ok(Value::Number(index))
}

//#sec-string.prototype.padend prototype.function
pub fn string_prototype_pad_end<X>(
    runtime: &mut Runtime<X>,
    cc: &mut CallContext,
) -> Result<Value, Error> {
    logger::debug!(event = "string_prototype_pad_end");
    string_padding_builtins_impl(runtime, cc, PaddingPlacement::End)
}

//#sec-string.prototype.padstart prototype.function
pub fn string_prototype_pad_start<X>(
    runtime: &mut Runtime<X>,
    cc: &mut CallContext,
) -> Result<Value, Error> {
    logger::debug!(event = "string_prototype_pad_start");
    string_padding_builtins_impl(runtime, cc, PaddingPlacement::Start)
}

// 22.1.3.17.1 StringPaddingBuiltinsImpl ( O, maxLength, fillString, placement )
fn string_padding_builtins_impl<X>(
    runtime: &mut Runtime<X>,
    cc: &mut CallContext,
    placement: PaddingPlacement,
) -> Result<Value, Error> {
    let o = cc.this().clone().into();
    require_object_coercible(o)?;
    let s = runtime.value_to_string(o)?;

    let args = cc.args();

    let max_length = args.first().unwrap_or(&Value::Undefined);
    let int_max_length = runtime.value_to_length(max_length)?;

    let string_length = s.len() as u64;
    if int_max_length <= string_length {
        return Ok(Value::String(s));
    }

    if int_max_length > u32::MAX as u64 {
        return runtime_todo!();
    }

    let fill_string = args.get(1).unwrap_or(&Value::Undefined).clone().into();
    let fill_string = match fill_string {
        Value2::UNDEFINED => SPACE,
        _ => runtime.value_to_string(fill_string)?,
    };

    string_pad(runtime, s, int_max_length as u32, fill_string, placement)
}

// 22.1.3.17.2 StringPad ( S, maxLength, fillString, placement )
fn string_pad<X>(
    runtime: &mut Runtime<X>,
    s: Handle<String>,
    max_length: u32,
    fill_string: Handle<String>,
    placement: PaddingPlacement,
) -> Result<Value, Error> {
    let string_length = s.len();
    if max_length <= string_length {
        return Ok(Value::String(s));
    }
    if fill_string.is_empty() {
        return Ok(Value::String(s));
    }
    let fill_len = max_length - string_length;
    let filler = runtime.make_string_filler(fill_string, fill_len);
    let result = match placement {
        PaddingPlacement::Start => runtime.concat_strings(filler, s),
        PaddingPlacement::End => runtime.concat_strings(s, filler),
    };
    Ok(Value::String(result))
}

enum PaddingPlacement {
    Start,
    End,
}

//#sec-string.prototype.repeat prototype.function
pub fn string_prototype_repeat<X>(
    runtime: &mut Runtime<X>,
    cc: &mut CallContext,
) -> Result<Value, Error> {
    logger::debug!(event = "string_prototype_repeat");

    let o = cc.this().clone().into();
    require_object_coercible(o)?;
    let s = runtime.value_to_string(o)?;

    let args = cc.args();

    let count = args.first().unwrap_or(&Value::Undefined);
    let n = runtime.value_to_integer_or_infinity(count)?;

    if n < 0.0 || n.is_infinite() {
        return range_error!();
    }

    if n == 0.0 {
        return Ok(Value::String(EMPTY));
    }

    if n > u32::MAX as f64 {
        return runtime_todo!();
    }

    let result = runtime.repeat_string(s, n as u32);
    Ok(Value::String(result))
}

//#sec-string.prototype.startswith prototype.function
pub fn string_prototype_starts_with<X>(
    runtime: &mut Runtime<X>,
    cc: &mut CallContext,
) -> Result<Value, Error> {
    logger::debug!(event = "string_prototype_starts_with");

    let o = cc.this().clone().into();
    require_object_coercible(o)?;
    let s = runtime.value_to_string(o)?;

    let args = cc.args();

    let search_str = args.first().unwrap_or(&Value::Undefined).clone().into();
    // TODO(feat): RegExp
    let search_str = runtime.value_to_string(search_str)?;

    let len = s.len();

    let pos = if let Some(position) = args.get(1) {
        runtime.value_to_integer_or_infinity(position)?
    } else {
        0.0
    };

    let start = pos.clamp(0.0, len as f64) as u32;

    let search_len = search_str.len();
    if search_len == 0 {
        return Ok(Value::Boolean(true));
    }

    let end = start + search_len;
    if end > len {
        return Ok(Value::Boolean(false));
    }

    // TODO(perf): inefficient
    let substring = s
        .code_units()
        .skip(start as usize)
        .take(search_len as usize);
    Ok(Value::Boolean(substring.eq(search_str.code_units())))
}

//#sec-string.prototype.substring prototype.function
pub fn string_prototype_substring<X>(
    runtime: &mut Runtime<X>,
    cc: &mut CallContext,
) -> Result<Value, Error> {
    logger::debug!(event = "string_prototype_substring");

    let o = cc.this().clone().into();
    require_object_coercible(o)?;
    let s = runtime.value_to_string(o)?;

    let args = cc.args();

    let len = s.len() as f64;

    let start = args.first().unwrap_or(&Value::Undefined);
    let int_start = runtime.value_to_integer_or_infinity(start)?;

    let int_end = if let Some(end) = args.get(1) {
        runtime.value_to_integer_or_infinity(end)?
    } else {
        len
    };

    let final_start = int_start.clamp(0.0, len);
    let final_end = int_end.clamp(0.0, len);

    let from = final_start.min(final_end) as u32;
    let to = final_start.max(final_end) as u32;

    if from == to {
        return Ok(Value::String(EMPTY));
    }

    let result = runtime.create_substring(s, from, to);
    Ok(Value::String(result))
}

//#sec-string.prototype.trim prototype.function
pub fn string_prototype_trim<X>(
    runtime: &mut Runtime<X>,
    cc: &mut CallContext,
) -> Result<Value, Error> {
    logger::debug!(event = "string_prototype_trim");
    trim_string(runtime, cc, true, true)
}

//#sec-string.prototype.trimend prototype.function
pub fn string_prototype_trim_end<X>(
    runtime: &mut Runtime<X>,
    cc: &mut CallContext,
) -> Result<Value, Error> {
    logger::debug!(event = "string_prototype_trim_end");
    trim_string(runtime, cc, false, true)
}

//#sec-string.prototype.trimstart prototype.function
pub fn string_prototype_trim_start<X>(
    runtime: &mut Runtime<X>,
    cc: &mut CallContext,
) -> Result<Value, Error> {
    logger::debug!(event = "string_prototype_trim_start");
    trim_string(runtime, cc, true, false)
}

// 22.1.3.32.1 TrimString ( string, where )
fn trim_string<X>(
    runtime: &mut Runtime<X>,
    cc: &mut CallContext,
    start: bool,
    end: bool,
) -> Result<Value, Error> {
    let o = cc.this().clone().into();
    require_object_coercible(o)?;
    let s = runtime.value_to_string(o)?;
    Ok(Value::String(runtime.trim_string(s, start, end)?))
}

fn is_non_whitespace(cp: u32) -> bool {
    char::from_u32(cp)
        .map(|c| !char::is_whitespace(c))
        .unwrap_or(true)
}

// helpers

impl<X> Runtime<X> {
    pub(crate) fn create_string_object(
        &mut self,
        this: Option<&Value>,
        args: &[Value],
        new: bool,
    ) -> Result<Value, Error> {
        logger::debug!(event = "create_string_object", ?this, ?args, new);
        let string = match args.first() {
            Some(v) => {
                // TODO: a. If NewTarget is undefined and value is a Symbol,
                // return SymbolDescriptiveString(value).
                self.value_to_string(v.clone().into())?
            }
            None => EMPTY,
        };
        // TODO(feat): NewTarget
        if new {
            let mut object = if let Some(&Value::Object(this)) = this {
                this
            } else {
                // 10.4.3.4 StringCreate ( value, prototype )
                let mut object = self.create_object();
                object.set_prototype(self.builtins.string_prototype);
                object
            };
            let length = string.len();
            object.set_string(string);
            // TODO: check the result
            let _ = object.define_own_property(
                Symbol::LENGTH.into(),
                Property::data_xxc(Value::Number(length as f64)),
            );
            Ok(Value::Object(object))
        } else {
            Ok(Value::String(string))
        }
    }

    pub(crate) fn trim_string(
        &mut self,
        string: Handle<String>,
        start: bool,
        end: bool,
    ) -> Result<Handle<String>, Error> {
        let start_index = if start {
            match string.position(is_non_whitespace) {
                Some(index) => index,
                None => return Ok(EMPTY),
            }
        } else {
            0
        };

        let end_index = if end {
            match string.last_position(is_non_whitespace) {
                Some(index) => {
                    debug_assert!(index < u32::MAX);
                    index + 1
                }
                None => unreachable!(),
            }
        } else {
            string.len()
        };

        let result = self.create_substring(string, start_index, end_index);
        Ok(result)
    }
}
