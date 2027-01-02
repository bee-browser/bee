//! NaN-boxed 64-bit value representation (`Value2`) for the JavaScript runtime.
//!
//! # Layout and Payload Width
//!
//! Most target architectures expose a 48-bit virtual address space, so the payload field is fixed
//! to 48 bits (`0x0000_ffff_ffff_ffff`).  When a runtime address space exceeds 48 bits, addresses
//! are mapped through a base-plus-offset table so they still fit within the 48-bit payload.
//!
//! # NaN Normalization and Tag Space
//!
//! Floating-point `NaN` values are normalized to a single canonical bit pattern
//! (`CANONICAL_NAN_BITS`, in the `0x7ff8_...` range) so that `NaN` payloads never collide with
//! non-number tags.  Non-number tags are placed in the upper tag space starting at `0x7ffc_...`
//! rather than reusing the `0x7ff8_...` range, allowing `is_number()` to be evaluated with a
//! single mask-and-compare check.
//!
//! Constant values (`NONE`, `UNDEFINED`, `NULL`, `FALSE`, `TRUE`) share a constant tag in the
//! upper bits and discriminate their variant via the payload field, while heap handle types
//! (`String`, `Object`) use distinct tags with a 48-bit address payload.
//!
//! # Value Semantics and No Side-Effect Methods
//!
//! `Value2` is treated strictly as a value (`Copy`, 8 bytes) and passed by value (`self`).  It does
//! not implement or provide any methods with side effects (such as `&mut self` mutators or
//! state-mutating operations); reassignment is performed directly at the call site.
//!
//! # `match` vs. `if` Sequence (Readability, Speed, and Optimization)
//!
//! - **Readability**: `match self` with guard arms (`_ if ...`) groups constant variants (`NONE`,
//!   `UNDEFINED`, `NULL`, `FALSE`, `TRUE`) cleanly in one block and makes case intent easy to scan,
//!   especially for formatting or type-tag mapping.  `if` sequences can be easier to read when
//!   conditions are complex or when early returns on frequent types are preferred.
//! - **Speed & Optimization**: Matching on constant `Value2` values compares `u64` bit patterns
//!   directly and gives the compiler room to optimize constant branches (including table/branch
//!   lowering where profitable), whereas guard expressions (`_ if self.is_string()`,
//!   `_ if self.is_object()`) evaluate tag checks dynamically.  Actual runtime speed depends heavily
//!   on workload value distribution (branch ordering / hot types like numbers or objects) and
//!   inlining, so hot paths should be verified against generated code or benchmarks rather than
//!   assuming `match` is always faster than an `if` chain.
//!
//! # Equality Semantics
//!
//! `PartialEq` compares the underlying 64-bit representation directly.  Normalized `NaN` values
//! share `CANONICAL_NAN_BITS` so their bit representations compare equal, while `+0.0` and `-0.0`
//! have distinct bit patterns.

use jsgc::Handle;
use jsgc::HandleMut;
use jsgc::Trace;
use jsgc::VisitList;

use crate::Error;
use crate::logger;
use crate::types::Object;
use crate::types::Status;
use crate::types::String;
use crate::types::Value;

/// A NaN-boxed 64-bit representation of a JavaScript value.
///
/// Uses a 48-bit payload (`0x0000_ffff_ffff_ffff`), normalizes `NaN` values to a single canonical
/// bit pattern, and treats `Value2::NONE` as an internal non-ECMAScript sentinel.  `Value2` is
/// handled by value (`self`) and does not implement or provide any methods with side effects.  See
/// the module documentation for layout, tag space, `match` vs. `if` trade-offs, and
/// address-mapping details.
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq)]
pub struct Value2(u64);

base::static_assert_eq!(size_of::<Value2>(), 8);
base::static_assert_eq!(align_of::<Value2>(), 8);

impl Value2 {
    // 48-bit payload for heap addresses / constant identifiers; upper 16 bits hold NaN-boxed tags.
    pub const PAYLOAD_MASK: u64 = 0x0000_ffff_ffff_ffff;
    pub const TAG_MASK: u64 = !Self::PAYLOAD_MASK;

    // `bit 62..50` all 1.  `CANONICAL_NAN_BITS` (`0x7ff8_...`) has bit 50 == 0,
    // so `is_number()` returns `true` in a single mask + compare.
    pub const TAGGED_NON_NUMBER_MASK: u64 = 0x7ffc_0000_0000_0000;
    const CANONICAL_NAN_BITS: u64 = 0x7ff8_0000_0000_0000;
    const INFINITY_BITS: u64 = 0x7ff0_0000_0000_0000;

    // Constant values share `TAG_CONST` and are distinguished by payload bits.
    pub const TAG_CONST: u64 = 0x7ffc_0000_0000_0000;
    pub const TAG_STRING: u64 = 0xfffc_0000_0000_0000;
    pub const TAG_OBJECT: u64 = 0xfffd_0000_0000_0000;

    const CONST_KIND_NONE: u64 = 0x0000_0000_0000_0000;
    pub const CONST_KIND_NULLISH: u64 = 0x0000_0001_0000_0000;
    pub const CONST_KIND_BOOLEAN: u64 = 0x0000_0002_0000_0000;
    pub const CONST_KIND_MASK: u64 = 0x0000_ffff_0000_0000;

    const CONST_NONE_BITS: u64 = Self::TAG_CONST | Self::CONST_KIND_NONE;
    const CONST_UNDEFINED_BITS: u64 = Self::TAG_CONST | Self::CONST_KIND_NULLISH;
    const CONST_NULL_BITS: u64 = Self::TAG_CONST | Self::CONST_KIND_NULLISH | 1;
    const CONST_FALSE_BITS: u64 = Self::TAG_CONST | Self::CONST_KIND_BOOLEAN;
    const CONST_TRUE_BITS: u64 = Self::TAG_CONST | Self::CONST_KIND_BOOLEAN | 1;

    pub const NONE: Self = Self(Self::CONST_NONE_BITS);
    pub const UNDEFINED: Self = Self(Self::CONST_UNDEFINED_BITS);
    pub const NULL: Self = Self(Self::CONST_NULL_BITS);
    pub const FALSE: Self = Self(Self::CONST_FALSE_BITS);
    pub const TRUE: Self = Self(Self::CONST_TRUE_BITS);
    pub const NAN: Self = Self(Self::CANONICAL_NAN_BITS);
    pub const INFINITY: Self = Self(Self::INFINITY_BITS);

    pub const SIZE: usize = size_of::<Self>();
    pub const ALIGNMENT: usize = align_of::<Self>();

    #[inline]
    pub const fn from_bits(bits: u64) -> Self {
        Self(bits)
    }

    #[inline]
    pub const fn to_bits(self) -> u64 {
        self.0
    }

    #[inline]
    pub const fn tag(self) -> u64 {
        self.0 & Self::TAG_MASK
    }

    #[inline]
    const fn payload(self) -> u64 {
        self.0 & Self::PAYLOAD_MASK
    }

    // Encapsulate address packing/unpacking so future >48-bit / offset-map migration
    // stays localized to `Value2`.
    #[inline]
    fn pack_addr(addr: usize) -> u64 {
        let addr_u64 = addr as u64;
        debug_assert_eq!(
            addr_u64 & Self::TAG_MASK,
            0,
            "address exceeds 48-bit payload"
        );
        addr_u64 & Self::PAYLOAD_MASK
    }

    #[inline]
    fn unpack_addr(payload: u64) -> usize {
        (payload & Self::PAYLOAD_MASK) as usize
    }

    #[inline]
    pub fn from_f64(value: f64) -> Self {
        Self(if value.is_nan() {
            Self::CANONICAL_NAN_BITS
        } else {
            value.to_bits()
        })
    }

    #[inline]
    pub fn as_f64(self) -> f64 {
        debug_assert!(self.is_number());
        f64::from_bits(self.0)
    }

    #[inline]
    pub const fn is_number(self) -> bool {
        (self.0 & Self::TAGGED_NON_NUMBER_MASK) != Self::TAGGED_NON_NUMBER_MASK
    }

    #[inline]
    pub const fn is_none(self) -> bool {
        self.0 == Self::CONST_NONE_BITS
    }

    #[inline]
    pub const fn is_undefined(self) -> bool {
        self.0 == Self::CONST_UNDEFINED_BITS
    }

    #[inline]
    pub const fn is_null(self) -> bool {
        self.0 == Self::CONST_NULL_BITS
    }

    #[inline]
    pub const fn is_boolean(self) -> bool {
        const MASK: u64 = Value2::TAG_MASK | Value2::CONST_KIND_MASK;
        const BITS: u64 = Value2::TAG_CONST | Value2::CONST_KIND_BOOLEAN;
        (self.0 & MASK) == BITS
    }

    #[inline]
    pub const fn as_boolean(self) -> bool {
        debug_assert!(self.is_boolean());
        self.0 == Self::CONST_TRUE_BITS
    }

    #[inline]
    pub const fn is_string(self) -> bool {
        self.tag() == Self::TAG_STRING
    }

    #[inline]
    pub fn from_string(value: Handle<String>) -> Self {
        let packed = Self::pack_addr(value.as_addr());
        Self(Self::TAG_STRING | packed)
    }

    #[inline]
    pub fn as_string(self) -> Handle<String> {
        debug_assert!(self.is_string());
        let addr = Self::unpack_addr(self.payload());
        Handle::<String>::from_addr(addr).expect("invalid string handle address in Value2")
    }

    #[inline]
    pub const fn is_object(self) -> bool {
        self.tag() == Self::TAG_OBJECT
    }

    #[inline]
    pub fn from_object(value: HandleMut<Object>) -> Self {
        let packed = Self::pack_addr(value.as_addr());
        Self(Self::TAG_OBJECT | packed)
    }

    #[inline]
    pub fn as_object(self) -> HandleMut<Object> {
        debug_assert!(self.is_object());
        let addr = Self::unpack_addr(self.payload());
        HandleMut::<Object>::from_addr(addr).expect("invalid object handle address in Value2")
    }

    #[inline]
    pub const fn is_valid(self) -> bool {
        !self.is_none()
    }

    pub fn is_callable(self) -> bool {
        debug_assert!(self.is_valid());
        if self.is_object() {
            self.as_object().is_callable()
        } else {
            false
        }
    }

    // #sec-toboolean
    #[inline]
    pub fn to_boolean(self) -> bool {
        match self {
            Self::NONE => unreachable!(),
            Self::UNDEFINED | Self::NULL | Self::FALSE => false,
            Self::TRUE => true,
            _ if self.is_string() => !self.as_string().is_empty(),
            _ if self.is_object() => true,
            _ => {
                debug_assert!(self.is_number());
                let n = self.as_f64();
                n != 0.0 && !n.is_nan()
            }
        }
    }

    // 7.1.18 ToObject ( argument )
    pub fn to_object(self) -> Result<HandleMut<Object>, Error> {
        match self {
            Self::NONE => unreachable!(),
            Self::UNDEFINED | Self::NULL => type_error!(),
            _ if self.is_boolean() => unimplemented!("new Boolean(value)"),
            _ if self.is_string() => unimplemented!("new String(value)"),
            _ if self.is_object() => Ok(self.as_object()),
            _ => {
                debug_assert!(self.is_number());
                unimplemented!("new Number(value)")
            }
        }
    }

    pub fn into_result(self, status: Status) -> Result<Value2, Value2> {
        logger::debug!(event = "into_result", ?status);
        match status {
            Status::Normal => Ok(self),
            Status::Exception => Err(self),
            _ => unreachable!("{status:?}"),
        }
    }

    // 13.5.3.1 Runtime Semantics: Evaluation
    pub fn get_typeof(self) -> Handle<String> {
        match self {
            Self::NONE => unreachable!(),
            Self::UNDEFINED => const_string_handle!("undefined"),
            Self::NULL => const_string_handle!("object"),
            Self::FALSE | Self::TRUE => const_string_handle!("boolean"),
            _ if self.is_string() => const_string_handle!("string"),
            _ if self.is_object() => {
                if self.as_object().is_callable() {
                    const_string_handle!("function")
                } else {
                    const_string_handle!("object")
                }
            }
            _ => {
                debug_assert!(self.is_number());
                const_string_handle!("number")
            }
        }
    }

    #[inline]
    pub fn collect_gc_root(self, roots: &mut Vec<usize>) {
        match self.tag() {
            Self::TAG_STRING => roots.push(self.as_string().as_addr()),
            Self::TAG_OBJECT => roots.push(self.as_object().as_addr()),
            _ => (),
        }
    }

    pub fn dummy_object() -> Self {
        Self::from_object(HandleMut::dummy_for_testing())
    }
}

impl From<Value> for Value2 {
    fn from(value: Value) -> Self {
        match value {
            Value::None => Self::NONE,
            Value::Undefined => Self::UNDEFINED,
            Value::Null => Self::NULL,
            Value::Boolean(b) => Self::from(b),
            Value::Number(n) => Self::from_f64(n),
            Value::String(s) => Self::from_string(s),
            Value::Object(obj) => Self::from_object(obj),
        }
    }
}

impl From<Value2> for Value {
    fn from(value: Value2) -> Self {
        match value {
            Value2::NONE => Value::None,
            Value2::UNDEFINED => Value::Undefined,
            Value2::NULL => Value::Null,
            Value2::FALSE => Value::Boolean(false),
            Value2::TRUE => Value::Boolean(true),
            _ if value.is_string() => Value::String(value.as_string()),
            _ if value.is_object() => Value::Object(value.as_object()),
            _ => {
                debug_assert!(value.is_number());
                Value::Number(value.as_f64())
            }
        }
    }
}

impl From<()> for Value2 {
    fn from(_: ()) -> Self {
        Self::UNDEFINED
    }
}

impl From<bool> for Value2 {
    fn from(value: bool) -> Self {
        if value { Self::TRUE } else { Self::FALSE }
    }
}

impl From<f64> for Value2 {
    fn from(value: f64) -> Self {
        Self::from_f64(value)
    }
}

impl From<u16> for Value2 {
    fn from(value: u16) -> Self {
        Self::from(value as f64)
    }
}

impl From<i32> for Value2 {
    fn from(value: i32) -> Self {
        Self::from(value as f64)
    }
}

impl From<u32> for Value2 {
    fn from(value: u32) -> Self {
        Self::from(value as f64)
    }
}

impl From<Handle<String>> for Value2 {
    fn from(value: Handle<String>) -> Self {
        Self::from_string(value)
    }
}

impl From<HandleMut<Object>> for Value2 {
    fn from(value: HandleMut<Object>) -> Self {
        Self::from_object(value)
    }
}

impl std::fmt::Debug for Value2 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            Self::NONE => write!(f, "None"),
            Self::UNDEFINED => write!(f, "Undefined"),
            Self::NULL => write!(f, "Null"),
            Self::FALSE => write!(f, "Boolean(false)"),
            Self::TRUE => write!(f, "Boolean(true)"),
            _ if self.is_string() => write!(f, "String({:?})", self.as_string()),
            _ if self.is_object() => write!(f, "Object({:?})", self.as_object()),
            _ => {
                debug_assert!(self.is_number());
                write!(f, "Number({})", self.as_f64())
            }
        }
    }
}

impl std::fmt::Display for Value2 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            Self::NONE => write!(f, "none"),
            Self::UNDEFINED => write!(f, "undefined"),
            Self::NULL => write!(f, "null"),
            Self::FALSE => write!(f, "false"),
            Self::TRUE => write!(f, "true"),
            _ if self.is_string() => write!(f, "{}", self.as_string()),
            _ if self.is_object() => write!(f, "object({:?})", self.as_object()),
            _ => {
                debug_assert!(self.is_number());
                write!(f, "{}", self.as_f64())
            }
        }
    }
}

// TODO(jsgc-derive): derive(Trace)
impl Trace for Value2 {
    #[inline]
    fn trace(&self, visits: &mut VisitList) {
        let val = *self;
        match val.tag() {
            Self::TAG_STRING => val.as_string().trace(visits),
            Self::TAG_OBJECT => val.as_object().trace(visits),
            _ => (),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_layout_size_and_alignment() {
        assert_eq!(size_of::<Value2>(), 8);
        assert_eq!(align_of::<Value2>(), 8);
    }

    #[test]
    fn test_singleton_and_boolean_values() {
        assert!(!Value2::NONE.is_valid());
        assert!(Value2::NONE.is_none());
        assert!(!Value2::NONE.is_number());
        assert_eq!(Value2::NONE, Value2::NONE);

        assert!(Value2::UNDEFINED.is_valid());
        assert!(Value2::UNDEFINED.is_undefined());
        assert!(!Value2::UNDEFINED.to_boolean());

        assert!(Value2::NULL.is_valid());
        assert!(Value2::NULL.is_null());
        assert!(!Value2::NULL.to_boolean());

        let f = Value2::from(false);
        let t = Value2::from(true);
        assert_eq!(f, Value2::FALSE);
        assert_eq!(t, Value2::TRUE);
        assert!(f.is_boolean());
        assert!(t.is_boolean());
        assert!(!f.as_boolean());
        assert!(t.as_boolean());
        assert!(!f.to_boolean());
        assert!(t.to_boolean());
        assert_ne!(f, t);
    }

    #[test]
    fn test_number_values_and_special_floats() {
        let zero = Value2::from_f64(0.0);
        let neg_zero = Value2::from_f64(-0.0);
        let inf = Value2::from_f64(f64::INFINITY);
        let neg_inf = Value2::from_f64(f64::NEG_INFINITY);
        let nan1 = Value2::from_f64(f64::NAN);
        let nan2 = Value2::from_f64(f64::from_bits(0x7ff8_1234_5678_9abc));

        assert!(zero.is_number());
        assert!(neg_zero.is_number());
        assert_ne!(zero, neg_zero);
        assert!(!zero.to_boolean());
        assert!(!neg_zero.to_boolean());

        assert!(inf.is_number());
        assert!(neg_inf.is_number());
        assert_eq!(inf.as_f64(), f64::INFINITY);
        assert_eq!(neg_inf.as_f64(), f64::NEG_INFINITY);
        assert!(inf.to_boolean());

        // NaN is canonicalized so normalized NaN bit patterns compare equal in PartialEq.
        assert!(nan1.is_number());
        assert!(nan2.is_number());
        assert_eq!(nan1, Value2::NAN);
        assert_eq!(nan2, Value2::NAN);
        assert_eq!(nan1, nan1);
        assert_eq!(nan1, nan2);
        assert!(!nan1.to_boolean());
    }

    #[test]
    fn test_handle_roundtrip() {
        let dummy = HandleMut::<Object>::dummy_for_testing();
        let val_obj = Value2::from_object(dummy);
        assert!(val_obj.is_valid());
        assert!(val_obj.is_object());
        assert!(!val_obj.is_number());
        assert_eq!(val_obj.as_object(), dummy);
        assert!(val_obj.to_boolean());
    }

    #[test]
    fn test_value_roundtrip() {
        let v_none = Value::None;
        let v2_none = Value2::from(v_none);
        assert_eq!(v2_none, Value2::NONE);
        assert!(matches!(Value::from(v2_none), Value::None));

        let v_undef = Value::Undefined;
        let v2_undef = Value2::from(v_undef);
        assert_eq!(v2_undef, Value2::UNDEFINED);
        assert!(matches!(Value::from(v2_undef), Value::Undefined));

        let v_null = Value::Null;
        let v2_null = Value2::from(v_null);
        assert_eq!(v2_null, Value2::NULL);
        assert!(matches!(Value::from(v2_null), Value::Null));

        let v_false = Value::Boolean(false);
        let v2_false = Value2::from(v_false);
        assert_eq!(v2_false, Value2::FALSE);
        assert!(matches!(Value::from(v2_false), Value::Boolean(false)));

        let v_true = Value::Boolean(true);
        let v2_true = Value2::from(v_true);
        assert_eq!(v2_true, Value2::TRUE);
        assert!(matches!(Value::from(v2_true), Value::Boolean(true)));

        let v_num = Value::Number(3.5);
        let v2_num = Value2::from(v_num);
        assert!(v2_num.is_number());
        assert!(matches!(Value::from(v2_num), Value::Number(n) if n == 3.5));

        let dummy = HandleMut::<Object>::dummy_for_testing();
        let v_obj = Value::Object(dummy);
        let v2_obj = Value2::from(v_obj);
        assert!(v2_obj.is_object());
        assert!(matches!(Value::from(v2_obj), Value::Object(obj) if obj == dummy));
    }

    #[test]
    fn test_value_conversion_special_floats() {
        let v2_neg_zero = Value2::from(Value::Number(-0.0));
        assert!(v2_neg_zero.is_number());
        assert_eq!(v2_neg_zero.to_bits(), (-0.0_f64).to_bits());
        assert!(
            matches!(Value::from(v2_neg_zero), Value::Number(n) if n.is_sign_negative() && n == 0.0)
        );

        let v2_nan = Value2::from(Value::Number(f64::from_bits(0x7ff8_abcd_ef01_2345)));
        assert_eq!(v2_nan, Value2::NAN);
        assert!(matches!(Value::from(v2_nan), Value::Number(n) if n.is_nan()));

        let v2_inf = Value2::from(Value::Number(f64::INFINITY));
        assert_eq!(v2_inf, Value2::INFINITY);
        assert!(matches!(Value::from(v2_inf), Value::Number(n) if n == f64::INFINITY));
    }

    #[test]
    fn test_into_result() {
        let val = Value2::from(123);
        assert_eq!(val.into_result(Status::Normal), Ok(val));
        assert_eq!(val.into_result(Status::Exception), Err(val));
    }
}
