//! Canonical JSON writer (IMPLEMENTATION_PLAN.md §7.11).
//!
//! Every persisted or printed veryn. document goes through this writer, so its bytes
//! depend only on the value written: never on insertion order, hash-map iteration
//! order, thread scheduling, or platform.
//!
//! Rules:
//! - **Values.** `null`, `true`/`false`, integers, strings, arrays, objects. There is no
//!   float path: [`ToCanonical`] has no impl for `f32` or `f64`, so a float field is a
//!   compile error.
//! - **Integers.** Decimal, no leading zeros, `-` only for negative values.
//! - **Strings.** `"` and `\` are escaped as `\"` and `\\`. The control characters
//!   U+0008, U+000C, U+000A, U+000D, U+0009 use `\b`, `\f`, `\n`, `\r`, `\t`. Every other
//!   character below U+0020 uses `\u00xx` with lowercase hex. Everything else, including
//!   U+007F, C1 controls, U+2028/U+2029, and non-ASCII text, is written as raw UTF-8.
//! - **Objects.** Struct fields appear in the order listed in [`canonical_struct!`]
//!   (fixed, not alphabetical). Map entries appear in key order; only string-backed keys
//!   are accepted ([`CanonicalKey`]), so entries are sorted by the key's UTF-8 bytes.
//!   `None` is written as `null` and the field is kept.
//! - **Arrays.** Elements appear in the order given. Callers sort before writing; sets
//!   are written in set order.
//! - **Compact form.** No whitespace at all. [`to_compact_string`] returns it with no
//!   trailing newline; this is the input to every digest (IMPLEMENTATION_PLAN.md §7.2).
//! - **Pretty form.** Two-space indent, one member or element per line, `": "` between
//!   key and value, and `{}` / `[]` for empty containers.
//! - **Documents.** [`to_compact_document`] and [`to_pretty_document`] end with exactly
//!   one `\n`. Line endings are always `\n`.
//!
//! These rules coincide with `serde_json`'s default compact and pretty formatters for
//! the values this writer accepts; the unit tests use that as an independent oracle.
//! Canonical output itself never goes through `serde_json`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// A value with exactly one canonical JSON encoding.
///
/// An implementation receives a [`ValueWriter`] by value and must return the
/// [`Written`] token that only a `ValueWriter` can produce, so every implementation
/// writes exactly one value. Prefer [`canonical_struct!`] and [`canonical_unit_enum!`],
/// which also make the compiler check that every field or variant is covered.
///
/// Integers, booleans, strings, options, sequences, sets, and string-keyed maps are
/// supported. This example is also the positive twin of each `compile_fail` example
/// below: each of those differs from it only in the part that must be rejected.
///
/// ```
/// use veryn_core::canon::to_compact_string;
///
/// struct Count {
///     n: u64,
/// }
/// veryn_core::canonical_struct!(Count { n });
///
/// struct Pair {
///     a: u64,
///     b: u64,
/// }
/// veryn_core::canonical_struct!(Pair { a, b });
///
/// assert_eq!(to_compact_string(&Count { n: 3 }), r#"{"n":3}"#);
/// assert_eq!(to_compact_string(&5_u32), "5");
/// assert_eq!(to_compact_string(&Pair { a: 1, b: 2 }), r#"{"a":1,"b":2}"#);
/// ```
///
/// Stable rustdoc does not check the error code on a `compile_fail` example; any
/// compile error passes it. The codes below were confirmed by compiling each snippet
/// separately (IMPLEMENTATION_PLAN.md §19, A1), and the positive twin above shows the
/// surrounding code compiles.
///
/// Floats are rejected at compile time, so canonical output can never contain one:
///
/// ```compile_fail,E0277
/// use veryn_core::canon::to_compact_string;
///
/// struct Ratio {
///     n: f64,
/// }
/// veryn_core::canonical_struct!(Ratio { n });
///
/// let _ = to_compact_string(&Ratio { n: 0.5 });
/// ```
///
/// ```compile_fail,E0277
/// let _ = veryn_core::canon::to_compact_string(&0.5_f32);
/// ```
///
/// [`canonical_struct!`] must list every field, so a field left out of the list is a
/// compile error rather than a silently missing member. From another crate, rustc
/// reports it as "pattern requires `..` due to inaccessible fields", which has no code:
///
/// ```compile_fail
/// struct Pair {
///     a: u64,
///     b: u64,
/// }
/// veryn_core::canonical_struct!(Pair { a });
/// ```
///
/// A field listed twice is also a compile error, so no object can repeat a key:
///
/// ```compile_fail,E0025
/// struct Pair {
///     a: u64,
///     b: u64,
/// }
/// veryn_core::canonical_struct!(Pair { a, b, a });
/// ```
pub trait ToCanonical {
    /// Writes `self` as exactly one canonical JSON value.
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written;
}

/// Proof that a [`ValueWriter`] wrote one value. Only this module can create it.
#[must_use = "return the token from `write_canonical`"]
pub struct Written(());

/// Writes one JSON value. Consumed by every method, so it writes at most once.
pub struct ValueWriter<'a> {
    buf: &'a mut Buffer,
}

/// Writes the members of one JSON object.
pub struct ObjectWriter<'a> {
    buf: &'a mut Buffer,
    empty: bool,
}

/// Writes the elements of one JSON array.
pub struct ArrayWriter<'a> {
    buf: &'a mut Buffer,
    empty: bool,
}

/// A map key that is written as a JSON object key.
///
/// Contract: `as_key` is injective, and `Ord` on the key type equals byte-wise `Ord` on
/// `as_key()`. Then map iteration order is exactly the sorted order of the written keys,
/// and no two entries can produce the same JSON key. Any other key type must be
/// converted to a string-backed key before writing.
pub trait CanonicalKey: Ord {
    /// The key text as written in the object.
    fn as_key(&self) -> &str;
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Style {
    Compact,
    Pretty,
}

struct Buffer {
    out: String,
    style: Style,
    depth: usize,
}

const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

impl Buffer {
    fn new(style: Style) -> Self {
        Self {
            out: String::new(),
            style,
            depth: 0,
        }
    }

    /// Starts a new line at the current depth (pretty form only).
    fn line_break(&mut self) {
        if self.style == Style::Pretty {
            self.out.push('\n');
            for _ in 0..self.depth {
                self.out.push_str("  ");
            }
        }
    }

    fn push_display(&mut self, value: impl std::fmt::Display) {
        use std::fmt::Write as _;
        // Writing into a String cannot fail.
        let _ = write!(self.out, "{value}");
    }

    fn push_string(&mut self, text: &str) {
        self.out.push('"');
        let mut pending = 0;
        for (index, byte) in text.bytes().enumerate() {
            let short = match byte {
                b'"' => "\\\"",
                b'\\' => "\\\\",
                0x08 => "\\b",
                0x0c => "\\f",
                b'\n' => "\\n",
                b'\r' => "\\r",
                b'\t' => "\\t",
                0x00..=0x1f => "",
                _ => continue,
            };
            // `index` is at an ASCII byte, so both slice ends are char boundaries.
            self.out.push_str(&text[pending..index]);
            if short.is_empty() {
                self.out.push_str("\\u00");
                self.out
                    .push(char::from(HEX_DIGITS[usize::from(byte >> 4)]));
                self.out
                    .push(char::from(HEX_DIGITS[usize::from(byte & 0x0f)]));
            } else {
                self.out.push_str(short);
            }
            pending = index + 1;
        }
        self.out.push_str(&text[pending..]);
        self.out.push('"');
    }
}

impl ValueWriter<'_> {
    /// Writes `null`.
    pub fn null(self) -> Written {
        self.buf.out.push_str("null");
        Written(())
    }

    /// Writes `true` or `false`.
    pub fn bool(self, value: bool) -> Written {
        self.buf.out.push_str(if value { "true" } else { "false" });
        Written(())
    }

    /// Writes an unsigned integer.
    pub fn u64(self, value: u64) -> Written {
        self.buf.push_display(value);
        Written(())
    }

    /// Writes a signed integer.
    pub fn i64(self, value: i64) -> Written {
        self.buf.push_display(value);
        Written(())
    }

    /// Writes a string with the escaping rules in the module documentation.
    pub fn str(self, value: &str) -> Written {
        self.buf.push_string(value);
        Written(())
    }

    /// Writes an object whose members `fill` adds in order.
    pub fn object(self, fill: impl FnOnce(&mut ObjectWriter<'_>)) -> Written {
        self.buf.out.push('{');
        self.buf.depth += 1;
        let mut members = ObjectWriter {
            buf: &mut *self.buf,
            empty: true,
        };
        fill(&mut members);
        let empty = members.empty;
        self.buf.depth -= 1;
        if !empty {
            self.buf.line_break();
        }
        self.buf.out.push('}');
        Written(())
    }

    /// Writes an array whose elements `fill` adds in order.
    pub fn array(self, fill: impl FnOnce(&mut ArrayWriter<'_>)) -> Written {
        self.buf.out.push('[');
        self.buf.depth += 1;
        let mut elements = ArrayWriter {
            buf: &mut *self.buf,
            empty: true,
        };
        fill(&mut elements);
        let empty = elements.empty;
        self.buf.depth -= 1;
        if !empty {
            self.buf.line_break();
        }
        self.buf.out.push(']');
        Written(())
    }

    /// Writes `value` through its own [`ToCanonical`] implementation.
    pub fn value<T: ToCanonical + ?Sized>(self, value: &T) -> Written {
        value.write_canonical(self)
    }
}

impl ObjectWriter<'_> {
    /// Adds one member. Names must be unique within the object;
    /// [`canonical_struct!`] guarantees that.
    pub fn field<T: ToCanonical + ?Sized>(&mut self, name: &str, value: &T) {
        if !self.empty {
            self.buf.out.push(',');
        }
        self.empty = false;
        self.buf.line_break();
        self.buf.push_string(name);
        self.buf.out.push(':');
        if self.buf.style == Style::Pretty {
            self.buf.out.push(' ');
        }
        let Written(()) = value.write_canonical(ValueWriter {
            buf: &mut *self.buf,
        });
    }
}

impl ArrayWriter<'_> {
    /// Adds one element.
    pub fn element<T: ToCanonical + ?Sized>(&mut self, value: &T) {
        if !self.empty {
            self.buf.out.push(',');
        }
        self.empty = false;
        self.buf.line_break();
        let Written(()) = value.write_canonical(ValueWriter {
            buf: &mut *self.buf,
        });
    }
}

fn render<T: ToCanonical + ?Sized>(value: &T, style: Style) -> String {
    let mut buf = Buffer::new(style);
    let Written(()) = value.write_canonical(ValueWriter { buf: &mut buf });
    buf.out
}

/// The compact form, with no trailing newline. This is the digest input.
pub fn to_compact_string<T: ToCanonical + ?Sized>(value: &T) -> String {
    render(value, Style::Compact)
}

/// The compact form as a document: [`to_compact_string`] plus one `\n`.
pub fn to_compact_document<T: ToCanonical + ?Sized>(value: &T) -> String {
    let mut document = render(value, Style::Compact);
    document.push('\n');
    document
}

/// The pretty form as a document, ending with one `\n`.
pub fn to_pretty_document<T: ToCanonical + ?Sized>(value: &T) -> String {
    let mut document = render(value, Style::Pretty);
    document.push('\n');
    document
}

/// Implements [`ToCanonical`] for a struct as a JSON object.
///
/// Members are written in the order listed, which is the struct's canonical field
/// order. The generated code destructures the struct without `..`, so a missing,
/// misspelled, or repeated field is a compile error.
#[macro_export]
macro_rules! canonical_struct {
    ($ty:ident { $($field:ident),+ $(,)? }) => {
        impl $crate::canon::ToCanonical for $ty {
            fn write_canonical(
                &self,
                out: $crate::canon::ValueWriter<'_>,
            ) -> $crate::canon::Written {
                let $ty { $($field),+ } = self;
                out.object(|members| {
                    $( members.field(::core::stringify!($field), $field); )+
                })
            }
        }
    };
}

/// Implements [`ToCanonical`] for a fieldless enum as a JSON string per variant.
///
/// The generated `match` has no wildcard arm, so a variant without a name is a
/// compile error.
#[macro_export]
macro_rules! canonical_unit_enum {
    ($ty:ident { $($variant:ident => $name:literal),+ $(,)? }) => {
        impl $crate::canon::ToCanonical for $ty {
            fn write_canonical(
                &self,
                out: $crate::canon::ValueWriter<'_>,
            ) -> $crate::canon::Written {
                out.str(match self {
                    $( $ty::$variant => $name, )+
                })
            }
        }
    };
}

impl ToCanonical for bool {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.bool(*self)
    }
}

macro_rules! unsigned_canonical {
    ($($t:ty),+) => {$(
        impl ToCanonical for $t {
            fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
                out.u64(u64::from(*self))
            }
        }
    )+};
}
unsigned_canonical!(u8, u16, u32, u64);

macro_rules! signed_canonical {
    ($($t:ty),+) => {$(
        impl ToCanonical for $t {
            fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
                out.i64(i64::from(*self))
            }
        }
    )+};
}
signed_canonical!(i8, i16, i32, i64);

impl ToCanonical for str {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.str(self)
    }
}

impl ToCanonical for String {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.str(self)
    }
}

impl<T: ToCanonical> ToCanonical for Option<T> {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        match self {
            Some(value) => value.write_canonical(out),
            None => out.null(),
        }
    }
}

impl<T: ToCanonical> ToCanonical for [T] {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.array(|elements| {
            for item in self {
                elements.element(item);
            }
        })
    }
}

impl<T: ToCanonical> ToCanonical for Vec<T> {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        self.as_slice().write_canonical(out)
    }
}

impl<T: ToCanonical> ToCanonical for BTreeSet<T> {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.array(|elements| {
            for item in self {
                elements.element(item);
            }
        })
    }
}

impl<K: CanonicalKey, V: ToCanonical> ToCanonical for BTreeMap<K, V> {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|members| {
            for (key, value) in self {
                members.field(key.as_key(), value);
            }
        })
    }
}

impl<T: ToCanonical + ?Sized> ToCanonical for &T {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        (**self).write_canonical(out)
    }
}

impl<T: ToCanonical + ?Sized> ToCanonical for Box<T> {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        (**self).write_canonical(out)
    }
}

impl<T: ToCanonical + ?Sized> ToCanonical for Arc<T> {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        (**self).write_canonical(out)
    }
}

impl CanonicalKey for String {
    fn as_key(&self) -> &str {
        self
    }
}

impl CanonicalKey for &str {
    fn as_key(&self) -> &str {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::proptest_config;
    use proptest::collection::{btree_map, btree_set, vec};
    use proptest::prelude::*;

    // ---- hand-written goldens -------------------------------------------------------

    struct Inner {
        name: String,
        tags: Vec<String>,
    }
    crate::canonical_struct!(Inner { name, tags });

    struct Outer {
        zeta: u32,
        alpha: Option<Inner>,
        empty_list: Vec<u64>,
        empty_map: BTreeMap<String, u64>,
        missing: Option<u64>,
    }
    crate::canonical_struct!(Outer {
        zeta,
        alpha,
        empty_list,
        empty_map,
        missing
    });

    fn outer() -> Outer {
        Outer {
            zeta: 7,
            alpha: Some(Inner {
                name: "ws".to_owned(),
                tags: vec!["a".to_owned(), "b".to_owned()],
            }),
            empty_list: Vec::new(),
            empty_map: BTreeMap::new(),
            missing: None,
        }
    }

    #[derive(Clone, Copy)]
    enum Color {
        Red,
        DarkGreen,
    }
    crate::canonical_unit_enum!(Color {
        Red => "red",
        DarkGreen => "dark_green",
    });

    #[test]
    fn scalars_have_one_spelling() {
        assert_eq!(to_compact_string(&true), "true");
        assert_eq!(to_compact_string(&false), "false");
        assert_eq!(to_compact_string(&0_u8), "0");
        assert_eq!(to_compact_string(&u64::MAX), "18446744073709551615");
        assert_eq!(to_compact_string(&-1_i32), "-1");
        assert_eq!(to_compact_string(&i64::MIN), "-9223372036854775808");
        assert_eq!(to_compact_string(""), r#""""#);
        assert_eq!(to_compact_string(&None::<u64>), "null");
    }

    #[test]
    fn strings_escape_exactly_the_documented_characters() {
        let input = "q\"b\\s/\u{8}\u{c}\n\r\t\u{0}\u{1}\u{1f}\u{7f}\u{80}\u{9f}\u{2028}\u{2029}é😀";
        let expected = concat!(
            r#""q\"b\\s/\b\f\n\r\t\u0000\u0001\u001f"#,
            "\u{7f}\u{80}\u{9f}\u{2028}\u{2029}é😀",
            "\""
        );
        assert_eq!(to_compact_string(input), expected);
    }

    #[test]
    fn struct_fields_keep_listed_order_in_compact_form() {
        assert_eq!(
            to_compact_string(&outer()),
            r#"{"zeta":7,"alpha":{"name":"ws","tags":["a","b"]},"empty_list":[],"empty_map":{},"missing":null}"#
        );
    }

    #[test]
    fn pretty_form_matches_hand_written_layout() {
        let expected = "{\n  \"zeta\": 7,\n  \"alpha\": {\n    \"name\": \"ws\",\n    \"tags\": [\n      \"a\",\n      \"b\"\n    ]\n  },\n  \"empty_list\": [],\n  \"empty_map\": {},\n  \"missing\": null\n}\n";
        assert_eq!(to_pretty_document(&outer()), expected);
    }

    #[test]
    fn none_is_null_and_the_field_is_kept() {
        struct Witness {
            path_witness: Option<String>,
        }
        crate::canonical_struct!(Witness { path_witness });
        assert_eq!(
            to_compact_string(&Witness { path_witness: None }),
            r#"{"path_witness":null}"#
        );
    }

    #[test]
    fn hash_input_has_no_newline_and_documents_end_with_exactly_one() {
        let compact = to_compact_string(&outer());
        assert!(!compact.contains('\n'));
        assert_eq!(to_compact_document(&outer()), format!("{compact}\n"));
        let pretty = to_pretty_document(&outer());
        assert!(pretty.ends_with("}\n") && !pretty.ends_with("\n\n"));
        assert_eq!(to_pretty_document(&7_u64), "7\n");
        assert_eq!(to_compact_document(&7_u64), "7\n");
    }

    #[test]
    fn map_keys_are_written_in_byte_order() {
        let mut map = BTreeMap::new();
        for (key, value) in [
            ("é", 6_u64),
            ("b", 5),
            ("a/b", 4),
            ("a.b", 3),
            ("a", 2),
            ("B", 1),
        ] {
            map.insert(key.to_owned(), value);
        }
        assert_eq!(
            to_compact_string(&map),
            r#"{"B":1,"a":2,"a.b":3,"a/b":4,"b":5,"é":6}"#
        );
    }

    #[test]
    fn sets_are_written_as_sorted_arrays() {
        let words: BTreeSet<String> = ["b", "a"].into_iter().map(str::to_owned).collect();
        let numbers: BTreeSet<u64> = [10, 2].into_iter().collect();
        assert_eq!(to_compact_string(&words), r#"["a","b"]"#);
        assert_eq!(to_compact_string(&numbers), "[2,10]");
    }

    #[test]
    fn unit_enum_variants_use_their_listed_names() {
        assert_eq!(to_compact_string(&Color::Red), r#""red""#);
        assert_eq!(to_compact_string(&Color::DarkGreen), r#""dark_green""#);
        assert_eq!(
            to_compact_string(&vec![Color::DarkGreen, Color::Red]),
            r#"["dark_green","red"]"#
        );
    }

    // ---- properties -----------------------------------------------------------------

    /// A JSON value tree for differential testing against `serde_json`.
    #[derive(Clone, Debug)]
    enum Tree {
        Null,
        Bool(bool),
        UInt(u64),
        Int(i64),
        Str(String),
        Arr(Vec<Tree>),
        Obj(BTreeMap<String, Tree>),
    }

    impl ToCanonical for Tree {
        fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
            match self {
                Tree::Null => out.null(),
                Tree::Bool(value) => out.bool(*value),
                Tree::UInt(value) => out.u64(*value),
                Tree::Int(value) => out.i64(*value),
                Tree::Str(value) => out.str(value),
                Tree::Arr(items) => out.value(items),
                Tree::Obj(members) => out.value(members),
            }
        }
    }

    /// Characters weighted toward the ones escaping must get right. `any::<String>()`
    /// excludes control characters, so it would never exercise the escape path.
    fn interesting_char() -> impl Strategy<Value = char> {
        prop_oneof![
            4 => proptest::char::range('\u{0}', '\u{1f}'),
            1 => Just('"'),
            1 => Just('\\'),
            1 => Just('/'),
            1 => Just('\u{7f}'),
            1 => proptest::char::range('\u{80}', '\u{9f}'),
            1 => Just('\u{2028}'),
            1 => Just('\u{2029}'),
            1 => proptest::char::range('\u{10000}', '\u{10ffff}'),
            4 => any::<char>(),
        ]
    }

    fn json_string() -> impl Strategy<Value = String> {
        vec(interesting_char(), 0..24).prop_map(|chars| chars.into_iter().collect())
    }

    fn tree() -> impl Strategy<Value = Tree> {
        let leaf = prop_oneof![
            Just(Tree::Null),
            any::<bool>().prop_map(Tree::Bool),
            any::<u64>().prop_map(Tree::UInt),
            any::<i64>().prop_map(Tree::Int),
            json_string().prop_map(Tree::Str),
        ];
        leaf.prop_recursive(4, 48, 6, |inner| {
            prop_oneof![
                vec(inner.clone(), 0..6).prop_map(Tree::Arr),
                btree_map(json_string(), inner, 0..6).prop_map(Tree::Obj),
            ]
        })
    }

    proptest! {
        #![proptest_config(proptest_config())]

        #[test]
        fn prop_strings_round_trip_through_an_independent_parser(text in json_string()) {
            let encoded = to_compact_string(text.as_str());
            prop_assert!(encoded.bytes().all(|byte| byte >= 0x20), "raw control byte in {encoded:?}");
            let decoded: String = serde_json::from_str(&encoded)
                .map_err(|err| TestCaseError::fail(format!("{err}: {encoded:?}")))?;
            prop_assert_eq!(decoded, text);
        }

        #[test]
        fn prop_tree_matches_serde_json_reference_formatting(value in tree()) {
            let compact = to_compact_string(&value);
            prop_assert!(compact.bytes().all(|byte| byte >= 0x20));
            let parsed: serde_json::Value = serde_json::from_str(&compact)
                .map_err(|err| TestCaseError::fail(format!("{err}: {compact:?}")))?;
            let reference_compact = serde_json::to_string(&parsed)
                .map_err(|err| TestCaseError::fail(err.to_string()))?;
            prop_assert_eq!(&compact, &reference_compact);

            let pretty = to_pretty_document(&value);
            let reference_pretty = serde_json::to_string_pretty(&parsed)
                .map_err(|err| TestCaseError::fail(err.to_string()))?;
            prop_assert_eq!(pretty, format!("{reference_pretty}\n"));
            prop_assert_eq!(to_compact_document(&value), format!("{compact}\n"));
        }

        #[test]
        fn prop_map_bytes_do_not_depend_on_insertion_order(
            (sorted, shuffled) in btree_map(json_string(), any::<u64>(), 0..16).prop_flat_map(|map| {
                let entries: Vec<(String, u64)> = map.into_iter().collect();
                (Just(entries.clone()), Just(entries).prop_shuffle())
            })
        ) {
            let first: BTreeMap<String, u64> = sorted.into_iter().collect();
            let mut second = BTreeMap::new();
            for (key, value) in shuffled {
                second.insert(key, value);
            }
            let compact = to_compact_string(&first);
            let parsed: serde_json::Value = serde_json::from_str(&compact)
                .map_err(|err| TestCaseError::fail(format!("{err}: {compact:?}")))?;
            prop_assert_eq!(parsed.as_object().map(serde_json::Map::len), Some(first.len()));
            prop_assert_eq!(compact, to_compact_string(&second));
            prop_assert_eq!(to_pretty_document(&first), to_pretty_document(&second));
        }

        #[test]
        fn prop_set_bytes_do_not_depend_on_insertion_order(
            (sorted, shuffled) in btree_set(json_string(), 0..16).prop_flat_map(|set| {
                let items: Vec<String> = set.into_iter().collect();
                (Just(items.clone()), Just(items).prop_shuffle())
            })
        ) {
            let first: BTreeSet<String> = sorted.into_iter().collect();
            let second: BTreeSet<String> = shuffled.into_iter().collect();
            let compact = to_compact_string(&first);
            let parsed: Vec<String> = serde_json::from_str(&compact)
                .map_err(|err| TestCaseError::fail(format!("{err}: {compact:?}")))?;
            prop_assert_eq!(parsed, first.iter().cloned().collect::<Vec<_>>());
            prop_assert_eq!(compact, to_compact_string(&second));
        }
    }
}
