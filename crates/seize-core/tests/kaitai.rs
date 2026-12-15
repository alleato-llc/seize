//! Kaitai Struct's own tests, run against seize's interpreter.
//!
//! `tests/kaitai` holds a copy of the language-neutral part of
//! kaitai_struct_tests (see its README): `spec/ks/*.kst` say which format
//! (`formats/<id>.ksy`) reads which file (`src/<data>`), and what must come
//! out: expressions and the values they must have, or that reading must
//! fail. Every test is run. `tests/kaitai/EXPECTED` lists the ones seize
//! does not pass yet, each with why; this test fails when one not listed
//! fails, and when one listed passes, so the list stays true.
//!
//! `KAITAI_TESTS=<checkout of kaitai_struct_tests>` runs a whole checkout
//! instead and prints how many pass, without comparing to the list.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use seize_core::structure::{imports, load, parse_and_eval, Limits, Spec};
use seize_core::Buffer;
use yaml_rust2::{Yaml, YamlLoader};

/// What one test came to.
#[derive(Debug, PartialEq)]
enum Outcome {
    Pass,
    Fail(String),
}

fn ksy_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            ksy_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "ksy") {
            out.push(path);
        }
    }
}

/// Every format under `formats/`, by id; or why it was refused. Then
/// seize's built-in formats, for the tests that import from Kaitai's
/// gallery (`/common/vlq_base128_le`).
fn formats(root: &Path) -> (Vec<Spec>, BTreeMap<String, String>) {
    let mut files = Vec::new();
    ksy_files(&root.join("formats"), &mut files);
    files.sort();
    let mut gallery = Vec::new();
    ksy_files(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("formats"),
        &mut gallery,
    );
    gallery.sort();
    files.extend(gallery);
    let mut specs = Vec::new();
    let mut refused = BTreeMap::new();
    for file in files {
        let id = file.file_stem().unwrap().to_string_lossy().into_owned();
        let text = fs::read_to_string(&file).unwrap();
        match load(&text) {
            Ok(spec) if specs.iter().any(|s: &Spec| s.id == spec.id) => {}
            Ok(spec) => specs.push(spec),
            Err(e) => {
                refused.insert(id, format!("refused: {e}"));
            }
        }
    }
    (specs, refused)
}

/// A KST value as an expression: KST writes ints and booleans as YAML,
/// everything else as expression text.
fn expression(y: &Yaml) -> Option<String> {
    Some(match y {
        Yaml::Integer(n) => n.to_string(),
        Yaml::Real(r) => r.clone(),
        Yaml::Boolean(b) => b.to_string(),
        Yaml::String(s) => s.clone(),
        _ => return None,
    })
}

fn run(root: &Path, kst: &Path, specs: &[Spec], refused: &BTreeMap<String, String>) -> Outcome {
    let text = fs::read_to_string(kst).unwrap();
    let doc = &YamlLoader::load_from_str(&text).unwrap()[0];
    let id = doc["id"].as_str().unwrap();
    let Some(spec) = specs.iter().find(|s| s.id == id) else {
        return Outcome::Fail(
            refused
                .get(id)
                .cloned()
                .unwrap_or_else(|| "no format".into()),
        );
    };
    let (mut found, missing) = imports(spec, specs);
    if let Some(first) = missing.first() {
        return Outcome::Fail(format!("import not found: {first}"));
    }
    for extra in doc["imports"].as_vec().into_iter().flatten() {
        let extra = extra.as_str().unwrap();
        match specs.iter().find(|s| s.id == extra) {
            Some(s) => found.push(s),
            None => return Outcome::Fail(format!("import not found: {extra}")),
        }
    }
    let data = fs::read(root.join("src").join(doc["data"].as_str().unwrap())).unwrap();
    let buffer = Buffer::from_bytes(data);

    if !doc["exception"].is_badvalue() {
        let (tree, _) = parse_and_eval(spec, &found, &buffer, Limits::default(), &[]);
        return if tree.problems().next().is_some() || tree.stopped.is_some() {
            Outcome::Pass
        } else {
            Outcome::Fail("read without a problem, but should fail".into())
        };
    }

    // For each assert: its value, and whether it is the one expected
    // (floats within a millionth, as Kaitai's own runners compare them).
    let mut exprs = Vec::new();
    let mut asserts = Vec::new();
    for a in doc["asserts"].as_vec().into_iter().flatten() {
        let Some(actual) = expression(&a["actual"]) else {
            return Outcome::Fail("an assert seize's runner cannot read".into());
        };
        // An assert that working it out fails: no expected value.
        let expected = match expression(&a["expected"]) {
            Some(e) => e,
            None if !a["exception"].is_badvalue() => "!".into(),
            None => return Outcome::Fail("an assert seize's runner cannot read".into()),
        };
        let check = match &a["expected"] {
            Yaml::Real(_) => format!(
                "({actual}) - ({expected}) < 0.000001 and ({expected}) - ({actual}) < 0.000001"
            ),
            _ => format!("({actual}) == ({expected})"),
        };
        exprs.push(actual.clone());
        exprs.push(check);
        asserts.push((actual, expected));
    }
    let refs: Vec<&str> = exprs.iter().map(String::as_str).collect();
    let (_, answers) = parse_and_eval(spec, &found, &buffer, Limits::default(), &refs);
    for (k, (actual, expected)) in asserts.iter().enumerate() {
        match (&answers[2 * k], &answers[2 * k + 1]) {
            (Err(_), _) if expected == "!" => {}
            (Ok(value), _) if expected == "!" => {
                return Outcome::Fail(format!("{actual} is {value}, but should fail"));
            }
            (Ok(null), _) if null == "null" && expected == "null" => {}
            (_, Ok(yes)) if yes == "true" => {}
            (Ok(value), _) => {
                return Outcome::Fail(format!("{actual} is {value}, not {expected}"));
            }
            (Err(why), _) => return Outcome::Fail(format!("{actual}: {why}")),
        }
    }
    Outcome::Pass
}

fn run_all(root: &Path) -> BTreeMap<String, Outcome> {
    let (specs, refused) = formats(root);
    let mut kst: Vec<PathBuf> = fs::read_dir(root.join("spec/ks"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "kst"))
        .collect();
    kst.sort();
    kst.iter()
        .map(|path| {
            let name = path.file_stem().unwrap().to_string_lossy().into_owned();
            // A panic is a failure of seize like any other, and the rest
            // still run.
            let outcome = std::panic::catch_unwind(|| run(root, path, &specs, &refused))
                .unwrap_or_else(|_| Outcome::Fail("panicked".into()));
            (name, outcome)
        })
        .collect()
}

/// `tests/kaitai/EXPECTED`: `name: why` for each test not passed yet.
fn expected_failures(root: &Path) -> BTreeMap<String, String> {
    let text = fs::read_to_string(root.join("EXPECTED")).unwrap_or_default();
    text.lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| {
            let (name, why) = l.split_once(':').unwrap_or((l, ""));
            (name.trim().to_owned(), why.trim().to_owned())
        })
        .collect()
}

#[test]
fn kaitai_struct_tests() {
    if let Some(checkout) = std::env::var_os("KAITAI_TESTS") {
        let results = run_all(Path::new(&checkout));
        let passed = results.values().filter(|o| **o == Outcome::Pass).count();
        for (name, outcome) in &results {
            if let Outcome::Fail(why) = outcome {
                println!("{name}: {why}");
            }
        }
        println!("passed {passed} of {}", results.len());
        return;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/kaitai");
    let results = run_all(&root);
    let listed = expected_failures(&root);
    assert!(results.len() > 300, "the tests are there");
    let mut wrong = Vec::new();
    for (name, outcome) in &results {
        match (outcome, listed.contains_key(name)) {
            (Outcome::Pass, true) => {
                wrong.push(format!("{name}: passes now; take it off EXPECTED"))
            }
            (Outcome::Fail(why), false) => wrong.push(format!("{name}: {why}")),
            _ => {}
        }
    }
    for name in listed.keys() {
        if !results.contains_key(name) {
            wrong.push(format!(
                "{name}: listed in EXPECTED, but there is no such test"
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
