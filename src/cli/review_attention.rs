use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;

use rexomp_exec::atomic::Atomic;
use rexomp_exec::find_on_path;
use rexomp_store::paths::StateDir;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::review_hunks::{DiffFile, Hunk, LineKind, number_lines, parse_diff};

const PROMPT_VERSION: &str = "5";
const TAB: &str = "    ";
const COMMANDS: [(&str, &str); 2] = [
    (
        "omp",
        "omp -p --no-session --no-tools --no-skills --no-rules --no-context-files --no-extensions --no-lsp --no-title --thinking off",
    ),
    (
        "claude",
        "claude -p --no-session-persistence --tools \"\" --strict-mcp-config --disable-slash-commands --effort low",
    ),
];

const PROMPT: &str = "You help a human review a code diff. Score each hunk below from 0 to 1 by how much of a human reviewer's attention it deserves: 1 = risky or subtle, read it carefully; 0 = trivial or mechanical.
Reply with raw JSON only: no markdown code fence, no prose, nothing else, in exactly this format:
{\"attention\":[{\"file\":1,\"hunk\":0,\"score\":0.8,\"lines\":[{\"line\":12,\"side\":\"RIGHT\",\"reason\":\"Leaked secret\",\"detail\":\"An API key is committed in clear text.\"}]}],\"steps\":[{\"step\":\"core\",\"group\":\"Parser\",\"why\":\"The parser now accepts tabs.\",\"files\":[1]}]}
`file` and `hunk` identify a hunk as given below: `file` is the number of its file in the `files` list; `hunk` is its 0-based index within its file. Each hunk line starts with its line number: the old one for a removed line, the new one otherwise.
Add `lines` only for a line that must not ship as is (leaked secret, debug output left in, destructive change, obvious bug): `line` is its number, `side` is \"LEFT\" for a removed line and \"RIGHT\" otherwise, `reason` is 2 to 5 words, `detail` is 1 or 2 sentences on why it must not ship. Omit `lines` otherwise.
Also sort every file of the diff into `steps`, so a reviewer reads related files together. `step` is one of: contract (types, interfaces, schemas, public signatures), usage (callers adapting to a changed API), core (the actual logic change), ai (files that steer coding agents: project rules, skills, agent context files such as .agents/rules/**, .agents/skills/**, AGENTS.md, CLAUDE.md, .cursor/rules, .omp/**), data (migrations, stored formats), removed (deleted files, dead code), mechanical (renames, moves, imports, formatting), tests, docs (documentation only: markdown, guides; never agent files, those go in `ai`), config (CI, dependencies, tooling and app configuration: lint and build config, feature flag files, env; never agent files, those go in `ai`), translations (i18n and locale files: locales/*.json, *.po, translation catalogs), generated (lockfiles, snapshots, generated code). List each file in exactly one entry, by its number in the `files` list. Add `group` (1 to 3 words) only when it helps split a step into 2 to 4 parts; those entries share the same `step`. `why` is one short sentence telling the reviewer what the entry changes.
";

#[derive(Clone, Deserialize, Serialize)]
struct AttentionOutput {
    attention: Vec<Value>,
    #[serde(default)]
    steps: Vec<Value>,
}

pub(super) fn add_attention(load: Value, dir: &StateDir, language: &str) -> Value {
    let Some(command) = find_command() else {
        return load;
    };
    add_attention_with(
        load,
        &dir.path().join("cache").join("attention"),
        (language != "English").then_some(language),
        &|prompt: &str| run_command(command, prompt),
    )
}

pub(super) fn warm_attention(diff: &str, name: &str, dir: &StateDir, language: &str) {
    let Some(command) = find_command() else {
        return;
    };
    let language = (language != "English").then_some(language);
    let files = parse_diff(diff);
    if files.iter().any(|file| !file.hunks.is_empty()) {
        get_output(
            &dir.path().join("cache").join("attention"),
            &to_cache_key(diff, language),
            &format!(" ({name})"),
            &files,
            language,
            &|prompt: &str| run_command(command, prompt),
        );
    }
}

fn add_attention_with(
    load: Value,
    cache: &Path,
    language: Option<&str>,
    run: &(impl Fn(&str) -> Result<String, String> + Sync),
) -> Value {
    let outputs = get_outputs(&load, cache, language, run);
    place_outputs(load, &outputs, language)
}

fn find_command() -> Option<&'static str> {
    COMMANDS
        .iter()
        .find(|(program, _)| find_on_path(program).is_some())
        .map(|(_, command)| *command)
}

fn run_command(command: &str, prompt: &str) -> Result<String, String> {
    let mut child = Command::new("sh")
        .args(["-c", command])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("cannot run sh: {error}"))?;
    let stdin = child.stdin.take();
    let output = thread::scope(|scope| {
        scope.spawn(|| stdin.map(|mut stdin| stdin.write_all(prompt.as_bytes())));
        child.wait_with_output()
    })
    .map_err(|error| format!("command failed: {error}"))?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
        .ok_or_else(|| {
            String::from_utf8_lossy(&output.stderr)
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .map_or_else(
                    || format!("command failed ({})", output.status),
                    str::to_owned,
                )
        })
}

fn find_diffs(load: &Value) -> &[Value] {
    load["diffs"]
        .as_array()
        .map_or(std::slice::from_ref(load), Vec::as_slice)
}

fn get_outputs(
    load: &Value,
    cache: &Path,
    language: Option<&str>,
    run: &(impl Fn(&str) -> Result<String, String> + Sync),
) -> HashMap<String, AttentionOutput> {
    let pending: HashMap<String, (&Value, Vec<DiffFile>)> = find_diffs(load)
        .iter()
        .filter_map(|diff| {
            let text = diff["diff"].as_str()?;
            let files = parse_diff(text);
            files
                .iter()
                .any(|file| !file.hunks.is_empty())
                .then(|| (to_cache_key(text, language), (diff, files)))
        })
        .collect();
    thread::scope(|scope| {
        pending
            .iter()
            .map(|(key, (diff, files))| {
                scope.spawn(move || {
                    let label = diff["name"]
                        .as_str()
                        .map(|name| format!(" ({name})"))
                        .unwrap_or_default();
                    get_output(cache, key, &label, files, language, run)
                        .map(|output| (key.clone(), output))
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .filter_map(|handle| handle.join().ok().flatten())
            .collect()
    })
}

fn get_output(
    cache: &Path,
    key: &str,
    label: &str,
    files: &[DiffFile],
    language: Option<&str>,
    run: &(impl Fn(&str) -> Result<String, String> + Sync),
) -> Option<AttentionOutput> {
    let file = cache.join(format!("{key}.json"));
    read_cached(&file).or_else(|| {
        eprintln!("step: Scoring hunks{label}");
        run(&build_attention_prompt(files, language))
            .and_then(|answer| parse_attention_output(&answer))
            .map(|output| map_file_numbers(output, files))
            .inspect(|output| {
                let _ = write_cached(cache, &file, output);
            })
            .inspect_err(|error| eprintln!("rexomp: attention failed{label}: {error}"))
            .ok()
    })
}

fn map_file_numbers(output: AttentionOutput, files: &[DiffFile]) -> AttentionOutput {
    AttentionOutput {
        attention: output
            .attention
            .into_iter()
            .filter_map(|entry| match entry {
                Value::Object(fields) => {
                    let path = fields
                        .get("file")
                        .and_then(|number| find_path(files, number))?;
                    Some(Value::Object(
                        fields
                            .into_iter()
                            .filter(|(field, _)| field != "file")
                            .chain([("path".to_owned(), path)])
                            .collect(),
                    ))
                }
                _ => None,
            })
            .collect(),
        steps: output
            .steps
            .into_iter()
            .map(|entry| match entry {
                Value::Object(fields) => Value::Object(
                    fields
                        .into_iter()
                        .map(|(field, value)| {
                            if field == "files" {
                                let paths: Vec<Value> = value
                                    .as_array()
                                    .map(|numbers| {
                                        numbers
                                            .iter()
                                            .filter_map(|number| find_path(files, number))
                                            .collect()
                                    })
                                    .unwrap_or_default();
                                (field, Value::from(paths))
                            } else {
                                (field, value)
                            }
                        })
                        .collect(),
                ),
                other => other,
            })
            .collect(),
    }
}

fn find_path(files: &[DiffFile], number: &Value) -> Option<Value> {
    number
        .as_u64()
        .and_then(|number| usize::try_from(number).ok()?.checked_sub(1))
        .and_then(|index| files.get(index))
        .map(|file| Value::from(file.path.as_str()))
}

fn to_cache_key(diff: &str, language: Option<&str>) -> String {
    Sha256::new()
        .chain_update(PROMPT_VERSION)
        .chain_update(
            language
                .map(|language| format!("\n{language}"))
                .unwrap_or_default(),
        )
        .chain_update("\n")
        .chain_update(diff)
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn read_cached(file: &Path) -> Option<AttentionOutput> {
    fs::read(file)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
}

fn write_cached(cache: &Path, file: &Path, output: &AttentionOutput) -> io::Result<()> {
    fs::create_dir_all(cache)?;
    Atomic::write(cache, file, &serde_json::to_vec(output)?)
}

fn place_outputs(
    load: Value,
    outputs: &HashMap<String, AttentionOutput>,
    language: Option<&str>,
) -> Value {
    match load {
        Value::Object(fields) if fields.get("diffs").is_some_and(Value::is_array) => Value::Object(
            fields
                .into_iter()
                .map(|(field, value)| match value {
                    Value::Array(diffs) if field == "diffs" => (
                        field,
                        diffs
                            .into_iter()
                            .map(|diff| attach_output(diff, outputs, language))
                            .collect(),
                    ),
                    value => (field, value),
                })
                .collect(),
        ),
        diff => attach_output(diff, outputs, language),
    }
}

fn attach_output(
    diff: Value,
    outputs: &HashMap<String, AttentionOutput>,
    language: Option<&str>,
) -> Value {
    let output = diff["diff"]
        .as_str()
        .and_then(|text| outputs.get(&to_cache_key(text, language)));
    match (diff, output) {
        (Value::Object(fields), Some(output)) => Value::Object(
            fields
                .into_iter()
                .chain([
                    (
                        "attention".to_owned(),
                        Value::from(output.attention.clone()),
                    ),
                    ("steps".to_owned(), Value::from(output.steps.clone())),
                ])
                .collect(),
        ),
        (diff, _) => diff,
    }
}

fn parse_attention_output(output: &str) -> Result<AttentionOutput, String> {
    let trimmed = output.trim();
    let parse = |text: &str| serde_json::from_str::<AttentionOutput>(text.trim());
    parse(trimmed)
        .or_else(|error| {
            [extract_fenced_block(trimmed), extract_braced_span(trimmed)]
                .into_iter()
                .flatten()
                .find_map(|candidate| parse(candidate).ok())
                .ok_or(error)
        })
        .map_err(|error| format!("unexpected attention output: {error}"))
}

fn extract_fenced_block(text: &str) -> Option<&str> {
    let opening = text.find("```")?;
    let after_opening = &text[opening + 3..];
    let body = &after_opening[after_opening.find('\n')? + 1..];
    body.find("```").map(|closing| &body[..closing])
}

fn extract_braced_span(text: &str) -> Option<&str> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    (start < end).then(|| &text[start..=end])
}

fn build_attention_prompt(files: &[DiffFile], language: Option<&str>) -> String {
    let listed: String = files
        .iter()
        .enumerate()
        .map(|(index, file)| format!("{}. {}\n", index + 1, file.path))
        .collect();
    let hunks: String = files
        .iter()
        .enumerate()
        .flat_map(|(number, file)| {
            file.hunks
                .iter()
                .enumerate()
                .map(move |(index, hunk)| format_hunk(number + 1, index, hunk))
        })
        .collect();
    let translation = language
        .map(|language| format!("Write `why` and `group` in {language}. Add `label` to each `steps` entry: the title of its `step` translated into {language}, from these English titles: contract=Contract, usage=Usage, core=Core, ai=AI rules & skills, data=Data, removed=Removed, mechanical=Mechanical, tests=Tests, docs=Docs, config=Config, translations=Translations, generated=Generated. Never translate a name from the code (component, prop, function, variable, type, file, CSS class...): keep it verbatim in backticks, e.g. \"the `ellipsisMenus`\", not a translation of it.\n"))
        .unwrap_or_default();
    format!(
        "{PROMPT}{translation}List only hunks scoring 0.4 or more and omit the others; an empty `attention` list is fine. Still list a hunk scoring below 0.4 when it has `lines`: flagged lines show whatever the hunk score.\nfiles:\n{listed}{hunks}"
    )
}

fn format_hunk(number: usize, index: usize, hunk: &Hunk) -> String {
    let lines: String = hunk
        .lines
        .iter()
        .zip(number_lines(hunk))
        .map(|(line, numbered)| {
            let (sign, number) = match line.kind {
                LineKind::Added => ('+', numbered.new),
                LineKind::Removed => ('-', numbered.old),
                LineKind::Context => (' ', numbered.new),
            };
            format!("{number:>4} {sign}{}\n", line.text.replace('\t', TAB))
        })
        .collect();
    format!("\nfile: {number}\nhunk: {index}\n{}\n{lines}", hunk.header)
}

#[cfg(test)]
mod tests;
