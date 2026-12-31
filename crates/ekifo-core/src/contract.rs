//! The frozen v0 contracts: the vocabulary and the JSON Schemas, loaded as data (ADR-001).

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::canonical::to_canonical;
use crate::model::EpistemicKind;
use crate::problem::{Problem, Rejection};

pub const VOCABULARY_VERSION: &str = "v0";
const JOURNAL_SCHEMA: &str = "journal-event.schema.json";
const INGEST_SCHEMA: &str = "ndjson-ingest.schema.json";
const RUN_MANIFEST_SCHEMA: &str = "run-manifest.schema.json";
const ANNOTATIONS: [&str; 6] = ["$schema", "$id", "title", "description", "$defs", "then"];

static V0: LazyLock<Contract> = LazyLock::new(Contract::load_v0);

#[derive(Debug, Deserialize)]
pub struct Vocabulary {
    pub vocabulary_version: String,
    pub kinds: Vec<Term>,
    pub predicates: Vec<Predicate>,
    pub epistemic_kinds: Vec<EpistemicKind>,
    pub current_state_epistemic_kinds: Vec<EpistemicKind>,
}

#[derive(Debug, Deserialize)]
pub struct Term {
    pub id: String,
}

#[derive(Debug, Deserialize)]
pub struct Predicate {
    pub id: String,
    pub subject_kinds: Vec<String>,
    pub object_kinds: Vec<String>,
    pub acyclic: bool,
    pub input_aliases: Vec<InputAlias>,
}

#[derive(Debug, Deserialize)]
pub struct InputAlias {
    pub alias: String,
    pub swaps_subject_and_object: bool,
}

impl Vocabulary {
    pub fn predicate(&self, id: &str) -> Option<&Predicate> {
        self.predicates.iter().find(|p| p.id == id)
    }

    /// Rewrites an input alias such as `located_in` to its canonical predicate.
    pub fn rewrite_alias(&self, structure: &mut Map<String, Value>) {
        let Some(name) = structure.get("predicate").and_then(Value::as_str) else {
            return;
        };
        let found = self.predicates.iter().find_map(|p| {
            let alias = p.input_aliases.iter().find(|a| a.alias == name)?;
            Some((p, alias.swaps_subject_and_object))
        });
        let Some((predicate, swaps)) = found else {
            return;
        };
        structure.insert("predicate".into(), Value::from(predicate.id.as_str()));
        if !swaps {
            return;
        }
        let subject = structure.remove("subject_id");
        let object = structure.remove("object_id");
        structure.extend(object.map(|id| ("subject_id".into(), id)));
        structure.extend(subject.map(|id| ("object_id".into(), id)));
    }

    /// Unknown terms get their own codes, ahead of any schema error.
    fn unknown_terms(&self, structure: &Value) -> Vec<Problem> {
        let is_known = |field: &str, term: &str| match field {
            "epistemic_kind" => self.epistemic_kinds.iter().any(|k| k.as_str() == term),
            "predicate" => self.predicate(term).is_some(),
            _ => self.kinds.iter().any(|k| k.id == term),
        };
        [
            ("epistemic_kind", "invalid_epistemic_kind"),
            ("predicate", "unknown_predicate"),
            ("kind", "unknown_kind"),
        ]
        .into_iter()
        .filter_map(|(field, code)| {
            let term = structure.get(field)?;
            let known = term.as_str().is_some_and(|term| is_known(field, term));
            (!known).then(|| Problem::new(code, format!("{field} {term}")))
        })
        .collect()
    }
}

/// The vocabulary and schemas of one contract version.
pub struct Contract {
    pub vocabulary: Vocabulary,
    schemas: HashMap<&'static str, Value>,
    patterns: HashMap<String, Regex>,
}

impl Contract {
    pub fn v0() -> &'static Contract {
        &V0
    }

    // The inputs are compiled in, so a failure here is a build defect that every test would hit.
    fn load_v0() -> Self {
        let sources = [
            (
                JOURNAL_SCHEMA,
                include_str!("../../../schemas/v0/journal-event.schema.json"),
            ),
            (
                INGEST_SCHEMA,
                include_str!("../../../schemas/v0/ndjson-ingest.schema.json"),
            ),
            (
                RUN_MANIFEST_SCHEMA,
                include_str!("../../../schemas/v0/run-manifest.schema.json"),
            ),
        ];
        let schemas: HashMap<_, Value> = sources
            .into_iter()
            .map(|(name, text)| (name, serde_json::from_str(text).expect("schema is JSON")))
            .collect();
        let mut patterns = HashMap::new();
        for schema in schemas.values() {
            collect_patterns(schema, &mut patterns);
        }
        let vocabulary =
            serde_json::from_str(include_str!("../../../schemas/v0/vocabulary.v0.json"))
                .expect("vocabulary matches its schema");
        Self {
            vocabulary,
            schemas,
            patterns,
        }
    }

    pub fn check_journal_event(&self, event: &Value) -> Result<(), Rejection> {
        self.check_record(event, JOURNAL_SCHEMA)
    }

    pub fn check_ingest_record(&self, record: &Value) -> Result<(), Rejection> {
        let mut canonical = record.clone();
        let structure = canonical.pointer_mut("/payload/structure");
        if let Some(fields) = structure.and_then(Value::as_object_mut) {
            self.vocabulary.rewrite_alias(fields);
        }
        Rejection::check(self.vocabulary.unknown_terms(structure_of(&canonical)))?;
        self.check_schema(record, INGEST_SCHEMA)
    }

    pub fn check_run_manifest(&self, manifest: &Value) -> Result<(), Rejection> {
        self.check_schema(manifest, RUN_MANIFEST_SCHEMA)
    }

    fn check_record(&self, record: &Value, schema: &'static str) -> Result<(), Rejection> {
        Rejection::check(self.vocabulary.unknown_terms(structure_of(record)))?;
        self.check_schema(record, schema)
    }

    fn check_schema(&self, record: &Value, schema: &'static str) -> Result<(), Rejection> {
        let mut errors = Vec::new();
        let place = Place {
            file: schema,
            at: "$",
        };
        self.validate(record, &self.schemas[schema], place, &mut errors);
        let problems = errors
            .into_iter()
            .map(|message| Problem::new("schema_violation", message))
            .collect();
        Rejection::check(problems)
    }

    fn validate(&self, value: &Value, schema: &Value, place: Place, errors: &mut Vec<String>) {
        let keywords = schema.as_object().expect("a schema is an object");
        for (keyword, argument) in keywords {
            self.apply_keyword(value, (keyword, argument), keywords, place, errors);
        }
    }

    fn passes(&self, value: &Value, schema: &Value, place: Place) -> bool {
        let mut errors = Vec::new();
        self.validate(value, schema, place, &mut errors);
        errors.is_empty()
    }

    fn apply_keyword(
        &self,
        value: &Value,
        (keyword, argument): (&str, &Value),
        schema: &Map<String, Value>,
        place: Place,
        errors: &mut Vec<String>,
    ) {
        let at = place.at;
        let mut require = |ok: bool, message: &str| {
            if !ok {
                errors.push(format!("{at} {message}"));
            }
        };
        match keyword {
            "$ref" => {
                let (target, file) = self.follow_ref(argument, place.file);
                self.validate(value, target, Place { file, at }, errors);
            }
            "type" => require(matches_type(value, argument), "has the wrong type"),
            "enum" => require(list(argument).contains(value), "is not an allowed value"),
            "const" => require(value == argument, "is not the required value"),
            "pattern" => {
                let pattern = &self.patterns[argument.as_str().expect("pattern is text")];
                let ok = value.as_str().is_none_or(|text| pattern.is_match(text));
                require(ok, "does not match its pattern");
            }
            "minLength" => {
                let ok = value
                    .as_str()
                    .is_none_or(|text| text.encode_utf16().count() as f64 >= number(argument));
                require(ok, "is too short");
            }
            "minimum" => {
                let ok = value.as_f64().is_none_or(|n| n >= number(argument));
                require(ok, "is too small");
            }
            "maximum" => {
                let ok = value.as_f64().is_none_or(|n| n <= number(argument));
                require(ok, "is too large");
            }
            "minItems" => {
                let ok = value
                    .as_array()
                    .is_none_or(|items| items.len() as f64 >= number(argument));
                require(ok, "has too few items");
            }
            "uniqueItems" => require(has_unique_items(value), "has duplicates"),
            "required" => {
                let Some(fields) = value.as_object() else {
                    return;
                };
                for name in list(argument).iter().filter_map(Value::as_str) {
                    require(fields.contains_key(name), &format!("is missing {name}"));
                }
            }
            "additionalProperties" => {
                let Some(fields) = value.as_object() else {
                    return;
                };
                let declared = schema.get("properties").and_then(Value::as_object);
                for name in fields.keys() {
                    let known = declared.is_some_and(|names| names.contains_key(name));
                    require(known, &format!("has unexpected field {name:?}"));
                }
            }
            "items" => {
                for (index, item) in value.as_array().into_iter().flatten().enumerate() {
                    let at = format!("{at}[{index}]");
                    self.validate(item, argument, place.child(&at), errors);
                }
            }
            "properties" => {
                for (name, child) in argument.as_object().into_iter().flatten() {
                    let Some(field) = value.get(name) else {
                        continue;
                    };
                    let at = format!("{at}.{name}");
                    self.validate(field, child, place.child(&at), errors);
                }
            }
            "allOf" => {
                for branch in list(argument) {
                    self.validate(value, branch, place, errors);
                }
            }
            "anyOf" => {
                let ok = list(argument)
                    .iter()
                    .any(|branch| self.passes(value, branch, place));
                require(ok, "matches no allowed form");
            }
            "if" => {
                if self.passes(value, argument, place) {
                    self.validate(value, &schema["then"], place, errors);
                }
            }
            other => assert!(
                ANNOTATIONS.contains(&other),
                "unsupported schema keyword {other}"
            ),
        }
    }

    fn follow_ref(&self, reference: &Value, file: &'static str) -> (&Value, &'static str) {
        let reference = reference.as_str().expect("$ref is text");
        let (target, pointer) = reference.split_once('#').expect("$ref has a pointer");
        let file = if target.is_empty() {
            file
        } else {
            *self.schemas.get_key_value(target).expect("known schema").0
        };
        let node = self.schemas[file].pointer(pointer).expect("$ref resolves");
        (node, file)
    }
}

#[derive(Clone, Copy)]
struct Place<'a> {
    file: &'static str,
    at: &'a str,
}

impl Place<'_> {
    fn child<'b>(&self, at: &'b str) -> Place<'b> {
        Place {
            file: self.file,
            at,
        }
    }
}

fn structure_of(record: &Value) -> &Value {
    record.pointer("/payload/structure").unwrap_or(&Value::Null)
}

fn list(argument: &Value) -> &[Value] {
    argument.as_array().expect("keyword takes a list")
}

fn number(argument: &Value) -> f64 {
    argument.as_f64().expect("keyword takes a number")
}

fn matches_type(value: &Value, argument: &Value) -> bool {
    let matches_one = |name: &Value| match name.as_str().expect("type is text") {
        "null" => value.is_null(),
        "boolean" => value.is_boolean(),
        "string" => value.is_string(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        "number" => value.is_number(),
        // An integral double counts as an integer, as it does in the reference validator.
        "integer" => value.as_f64().is_some_and(|n| n.fract() == 0.0),
        other => panic!("unsupported schema type {other}"),
    };
    match argument {
        Value::Array(names) => names.iter().any(matches_one),
        name => matches_one(name),
    }
}

fn has_unique_items(value: &Value) -> bool {
    let Some(items) = value.as_array() else {
        return true;
    };
    let distinct: std::collections::HashSet<_> = items.iter().map(to_canonical).collect();
    distinct.len() == items.len()
}

fn collect_patterns(node: &Value, patterns: &mut HashMap<String, Regex>) {
    match node {
        Value::Object(fields) => {
            if let Some(Value::String(pattern)) = fields.get("pattern") {
                let regex = Regex::new(pattern).expect("schema pattern compiles");
                patterns.insert(pattern.clone(), regex);
            }
            fields.values().for_each(|v| collect_patterns(v, patterns));
        }
        Value::Array(items) => items.iter().for_each(|v| collect_patterns(v, patterns)),
        _ => {}
    }
}
