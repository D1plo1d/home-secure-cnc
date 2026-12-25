// SPDX-License-Identifier: AGPL-3.0-or-later

//! Turns `proto/shop.proto` into Rust: for each message a struct, as other makers of
//! protocol buffers for Rust have them, and the two small functions of `Fields` that say
//! which of its fields has which number.

use protobuf::descriptor::field_descriptor_proto::{Label, Type};
use protobuf::descriptor::{
    DescriptorProto, EnumDescriptorProto, FieldDescriptorProto, FileDescriptorProto,
};
use std::fmt::Write;
use std::{env, fs, path::Path};

fn main() {
    println!("cargo:rerun-if-changed=../../proto");
    let set = protobuf_parse::Parser::new()
        .pure()
        .include("../../proto")
        .input("../../proto/shop.proto")
        .file_descriptor_set()
        .expect("the schema");
    let file = &set.file[0];
    let mut out = String::new();
    for it in &file.enum_type {
        enumeration(&mut out, it);
    }
    for message in &file.message_type {
        write_message(&mut out, file, message);
        // The highest number that a field of a record has: see `unknown`.
        if ["Sheet", "Tally"].contains(&message.name()) {
            let highest = message.field.iter().map(|field| field.number()).max();
            let (name, highest) = (message.name(), highest.unwrap_or(0));
            let upper = name.to_uppercase();
            let _ = writeln!(
                out,
                "/// The highest number of a field of a [`{name}`].\npub const {upper}: u32 = {highest};"
            );
        }
    }
    // For the tests: any message, read and written again.
    out += "#[cfg(test)]\nfn again(name: &str, bytes: &[u8]) -> Option<Vec<u8>> {\nmatch name {\n";
    for message in &file.message_type {
        let name = message.name();
        let _ = writeln!(
            out,
            "\"{name}\" => {name}::decode(bytes).ok().map(|m| m.encode_to_vec()),"
        );
    }
    out += "_ => None,\n}\n}\n";
    let to = env::var("OUT_DIR").expect("set by cargo");
    fs::write(Path::new(&to).join("schema.rs"), out).expect("room");
}

/// `some_words` or `SOME_WORDS` as `SomeWords`.
fn camel(name: &str) -> String {
    let words = name.split('_').map(|word| {
        let (first, rest) = word.split_at(1);
        first.to_uppercase() + &rest.to_lowercase()
    });
    words.collect()
}

fn snake(name: &str) -> String {
    let mut out = String::new();
    for letter in name.chars() {
        if letter.is_uppercase() && !out.is_empty() {
            out.push('_');
        }
        out.extend(letter.to_lowercase());
    }
    out
}

fn enumeration(out: &mut String, it: &EnumDescriptorProto) {
    let name = it.name();
    let _ = writeln!(
        out,
        "#[derive(Clone, Copy, Debug, PartialEq, Eq)]\n#[repr(i32)]\npub enum {name} {{"
    );
    for value in &it.value {
        let _ = writeln!(out, "{} = {},", camel(value.name()), value.number());
    }
    let _ = writeln!(
        out,
        "}}\nimpl From<{name}> for i32 {{ fn from(it: {name}) -> i32 {{ it as i32 }} }}\n\
         impl TryFrom<i32> for {name} {{ type Error = DecodeError;\n\
         fn try_from(number: i32) -> Result<Self, DecodeError> {{ Ok(match number {{"
    );
    for value in &it.value {
        let _ = writeln!(out, "{} => Self::{},", value.number(), camel(value.name()));
    }
    *out += "_ => return Err(DecodeError),\n}) } }\n";
}

/// What a field is in Rust, and what `Slot` and `Writer` call that.
fn kind(field: &FieldDescriptorProto) -> (String, &'static str, &'static str) {
    let (rust, slot, put) = match field.type_() {
        Type::TYPE_UINT32 => ("u32", "U32", "u32"),
        Type::TYPE_UINT64 => ("u64", "U64", "u64"),
        Type::TYPE_SINT32 => ("i32", "Signed", "signed"),
        Type::TYPE_ENUM => ("i32", "Enum", "one_of"),
        Type::TYPE_BOOL => ("bool", "Bool", "bool"),
        Type::TYPE_FLOAT => ("f32", "F32", "f32"),
        Type::TYPE_FIXED32 => ("u32", "Fixed", "fixed"),
        Type::TYPE_STRING => ("String", "Text", "text"),
        Type::TYPE_BYTES => ("Vec<u8>", "Bytes", "bytes"),
        Type::TYPE_MESSAGE => {
            let name = field.type_name().rsplit('.').next().unwrap_or_default();
            return (name.into(), "Message", "message");
        }
        other => panic!("hs-wire does not know {other:?} yet"),
    };
    (rust.into(), slot, put)
}

fn is_text(field: &FieldDescriptorProto) -> bool {
    matches!(field.type_(), Type::TYPE_STRING | Type::TYPE_BYTES)
}

fn is_many(field: &FieldDescriptorProto) -> bool {
    field.label() == Label::LABEL_REPEATED
}

/// Whether a message is a few numbers and nothing else.
fn is_plain(file: &FileDescriptorProto, message: &DescriptorProto) -> bool {
    message.field.iter().all(|field| {
        let of = |name: &str| file.message_type.iter().find(|m| m.name() == name);
        !is_many(field)
            && !is_text(field)
            && (field.type_() != Type::TYPE_MESSAGE
                || of(&kind(field).0).is_some_and(|inner| is_plain(file, inner)))
    })
}

fn write_message(out: &mut String, file: &FileDescriptorProto, message: &DescriptorProto) {
    let name = message.name();
    let copy = if is_plain(file, message) {
        "Copy, "
    } else {
        ""
    };
    // An `optional` is one of a single one, by itself.
    let choice = |field: &FieldDescriptorProto| match field.proto3_optional() {
        true => None,
        false => field.oneof_index,
    };
    let choices: Vec<(i32, &str)> = (0..)
        .zip(message.oneof_decl.iter().map(|of| of.name()))
        .filter(|(at, _)| message.field.iter().any(|field| choice(field) == Some(*at)))
        .collect();
    let of = |at: i32| message.field.iter().filter(move |f| choice(f) == Some(at));

    let _ = writeln!(
        out,
        "#[derive(Clone, {copy}Debug, Default, PartialEq)]\npub struct {name} {{"
    );
    for field in message.field.iter().filter(|field| choice(field).is_none()) {
        let rust = kind(field).0;
        let rust = if is_many(field) {
            format!("Vec<{rust}>")
        } else if field.proto3_optional() || field.type_() == Type::TYPE_MESSAGE {
            format!("Option<{rust}>")
        } else {
            rust
        };
        let _ = writeln!(out, "pub {}: {rust},", field.name());
    }
    let module = snake(name);
    for (_, choice) in &choices {
        let _ = writeln!(out, "pub {choice}: Option<{module}::{}>,", camel(choice));
    }
    *out += "}\n";
    if !choices.is_empty() {
        let _ = writeln!(
            out,
            "pub mod {module} {{\n#[allow(unused_imports)] use super::*;"
        );
        for (at, choice) in &choices {
            let _ = writeln!(
                out,
                "#[derive(Clone, {copy}Debug, PartialEq)]\npub enum {} {{",
                camel(choice)
            );
            for field in of(*at) {
                let _ = writeln!(
                    out,
                    "{}({}{}),",
                    camel(field.name()),
                    if field.type_() == Type::TYPE_MESSAGE {
                        "super::"
                    } else {
                        ""
                    },
                    kind(field).0
                );
            }
            *out += "}\n";
        }
        *out += "}\n";
    }

    let _ = writeln!(
        out,
        "impl Message for {name} {{}}\nimpl Fields for {name} {{\n\
         #[allow(unused_variables)]\nfn field(&mut self, number: u32) -> Option<Slot<'_>> {{\nSome(match number {{"
    );
    for field in &message.field {
        let (number, field_name, (_, slot, _)) = (field.number(), field.name(), kind(field));
        let is_message = field.type_() == Type::TYPE_MESSAGE;
        let _ = write!(out, "{number} => ");
        let _ = if let Some(at) = choice(field) {
            let choice = choices
                .iter()
                .find(|(i, _)| *i == at)
                .expect("it is there")
                .1;
            let variant = format!("{module}::{}::{}", camel(choice), camel(field_name));
            writeln!(
                out,
                "{{ if !matches!(self.{choice}, Some({variant}(_))) {{ self.{choice} = Some({variant}(Default::default())); }}\n\
                 let Some({variant}(it)) = &mut self.{choice} else {{ return None }}; Slot::{slot}(it) }}"
            )
        } else if is_many(field) && is_message {
            writeln!(
                out,
                "{{ self.{field_name}.push(Default::default()); Slot::Message(self.{field_name}.last_mut()?) }}"
            )
        } else if is_many(field) {
            writeln!(out, "Slot::{slot}s(&mut self.{field_name}),")
        } else if is_message || field.proto3_optional() {
            writeln!(
                out,
                "Slot::{slot}(self.{field_name}.get_or_insert_with(Default::default)),"
            )
        } else {
            writeln!(out, "Slot::{slot}(&mut self.{field_name}),")
        };
    }
    *out += "_ => return None,\n})\n}\n#[allow(unused_variables)]\nfn write(&self, out: &mut Writer<'_>) {\n";
    for field in message.field.iter().filter(|field| choice(field).is_none()) {
        let (number, field_name, (_, _, put)) = (field.number(), field.name(), kind(field));
        let by = if is_text(field) || put == "message" {
            ""
        } else {
            "*"
        };
        let _ = if is_many(field) && put == "message" {
            writeln!(
                out,
                "for it in &self.{field_name} {{ out.message({number}, it); }}"
            )
        } else if is_many(field) {
            writeln!(out, "out.{put}s({number}, &self.{field_name});")
        } else if put == "message" || field.proto3_optional() {
            writeln!(
                out,
                "if let Some(it) = &self.{field_name} {{ out.{put}({number}, {by}it); }}"
            )
        } else {
            let by = if is_text(field) { "&" } else { "" };
            let there = match field.type_() {
                Type::TYPE_BOOL => format!("self.{field_name}"),
                Type::TYPE_FLOAT => format!("self.{field_name}.to_bits() != 0"),
                Type::TYPE_STRING | Type::TYPE_BYTES => format!("!self.{field_name}.is_empty()"),
                _ => format!("self.{field_name} != 0"),
            };
            writeln!(
                out,
                "if {there} {{ out.{put}({number}, {by}self.{field_name}); }}"
            )
        };
    }
    for (at, choice) in &choices {
        let _ = writeln!(out, "match &self.{choice} {{\nNone => {{}}");
        for field in of(*at) {
            let (number, (_, _, put)) = (field.number(), kind(field));
            let by = if is_text(field) || put == "message" {
                ""
            } else {
                "*"
            };
            let _ = writeln!(
                out,
                "Some({module}::{}::{}(it)) => out.{put}({number}, {by}it),",
                camel(choice),
                camel(field.name())
            );
        }
        *out += "}\n";
    }
    *out += "}\n}\n";
}
