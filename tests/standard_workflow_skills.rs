use std::fs;
use std::path::{Path, PathBuf};

#[test]
fn repository_workflow_crates_have_agent_skills() -> Result<(), Box<dyn std::error::Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut workflow_crates = Vec::new();
    collect_workflow_crates(root, root, &mut workflow_crates)?;
    workflow_crates.sort();

    assert!(
        !workflow_crates.is_empty(),
        "repository should contain workflow crates"
    );

    let mut missing = Vec::new();
    for crate_dir in workflow_crates {
        let workflow_id = workflow_id_from_manifest(&crate_dir.join("Cargo.toml"))?;
        let skill_root = crate_dir.join(".agent/skills");
        let mut found = false;
        if let Ok(entries) = fs::read_dir(&skill_root) {
            for entry in entries.flatten() {
                let skill_path = entry.path().join("SKILL.md");
                let Ok(skill) = fs::read_to_string(&skill_path) else {
                    continue;
                };
                if skill_has_documented_entrypoints(&skill, &workflow_id) {
                    found = true;
                    break;
                }
            }
        }
        if !found {
            missing.push(format!("{} ({workflow_id})", crate_dir.display()));
        }
    }

    assert!(
        missing.is_empty(),
        "workflow crates missing agent skills with authorized entrypoint examples:\n{}",
        missing.join("\n")
    );
    Ok(())
}

fn skill_has_documented_entrypoints(source: &str, workflow_id: &str) -> bool {
    if !skill_has_frontmatter(source) || !source.contains(workflow_id) {
        return false;
    }
    match workflow_id {
        "lightflow.xry_batch_control" | "lightflow.xry_batch_produce" => {
            skill_has_restricted_xry_examples(source, workflow_id)
        }
        _ => {
            source.contains("lfw run") && source.contains(&format!("/workflows/{workflow_id}/run"))
        }
    }
}

fn skill_has_restricted_xry_examples(source: &str, workflow_id: &str) -> bool {
    // These two deployed workflows explicitly forbid the generic CLI and HTTP entrypoints.
    const BOUNDARY: &str = "Its deployed `lightflow.command.v1` runtime is a closed \
        `process.command.v1` boundary for this exact workflow only. On `xry`, invoke it \
        only through `/srv/.lightflow/bin/lfw-xry`; bare `lfw`, HTTP endpoints, the \
        dispatcher, release binaries, the gateway, and all direct XRY tools are forbidden.";
    if !source
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .contains(BOUNDARY)
    {
        return false;
    }

    let command = format!("/srv/.lightflow/bin/lfw-xry run {workflow_id}");
    let mut found = false;
    let mut sections = source.split("```");
    sections.next();
    while let Some(block) = sections.next() {
        if sections.next().is_none() {
            return false;
        }
        let Some((language, commands)) = block.split_once('\n') else {
            return false;
        };
        if language.trim() != "bash" {
            return false;
        }
        let mut continued = false;
        for line in commands.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                if continued {
                    return false;
                }
                continue;
            }
            let argument = line.strip_suffix('\\').unwrap_or(line).trim_end();
            if continued {
                if !xry_input_is_json_literal(argument) {
                    return false;
                }
            } else if argument == command {
                found = true;
            } else {
                return false;
            }
            continued = line.ends_with('\\');
        }
        if continued {
            return false;
        }
    }
    found
}

fn xry_input_is_json_literal(line: &str) -> bool {
    let Some((key, value)) = line
        .strip_prefix("--input ")
        .and_then(|arg| arg.split_once('='))
    else {
        return false;
    };
    if key.is_empty()
        || !key
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
    {
        return false;
    }
    if let Some(quoted) = value.strip_prefix('\'') {
        return quoted.strip_suffix('\'').is_some_and(|json| {
            !json.contains('\'') && serde_json::from_str::<serde_json::Value>(json).is_ok()
        });
    }
    matches!(
        serde_json::from_str::<serde_json::Value>(value),
        Ok(serde_json::Value::Bool(_) | serde_json::Value::Number(_) | serde_json::Value::Null)
    )
}

#[test]
fn restricted_xry_skills_enforce_the_deployed_entrypoint() -> Result<(), Box<dyn std::error::Error>>
{
    let root =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("projects/lightflow-auto-editing/workflows");
    for (workflow_id, skill_path) in [
        (
            "lightflow.xry_batch_control",
            "xry_batch_control/.agent/skills/lightflow-xry-batch-control/SKILL.md",
        ),
        (
            "lightflow.xry_batch_produce",
            "xry_batch_produce/.agent/skills/xry-lightflow-batch-production/SKILL.md",
        ),
    ] {
        let source = fs::read_to_string(root.join(skill_path))?;
        assert!(skill_has_documented_entrypoints(&source, workflow_id));
        let command = format!("/srv/.lightflow/bin/lfw-xry run {workflow_id}");
        let subject = "--input subject='\"S01\"'";
        for (case, invalid) in [
            ("missing invocation", source.replace(&command, "")),
            (
                "wrong wrapper",
                source.replace(&command, &format!("/tmp/lfw-xry run {workflow_id}")),
            ),
            (
                "wrong workflow",
                source.replace(&command, &format!("{command}_other")),
            ),
            (
                "commented invocation",
                source.replace(&command, &format!("# {command}")),
            ),
            ("unclosed fence", {
                let (before, after) = source.rsplit_once("```").expect("skill has a code fence");
                format!("{before}{after}")
            }),
            (
                "missing boundary",
                source.replace("are forbidden", "are available"),
            ),
            (
                "missing frontmatter",
                source.replacen("name:", "missing-name:", 1),
            ),
            (
                "bare CLI example",
                format!("{source}\n```bash\nlfw run {workflow_id}\n```\n"),
            ),
            (
                "HTTP example",
                format!("{source}\n```http\nPOST /workflows/{workflow_id}/run\n```\n"),
            ),
            (
                "inline bare CLI",
                source.replace(subject, &format!("{subject}; lfw run {workflow_id}")),
            ),
            (
                "inline HTTP",
                source.replace(
                    subject,
                    &format!("{subject}; curl http://localhost/workflows/{workflow_id}/run"),
                ),
            ),
            (
                "command substitution",
                source.replace(
                    subject,
                    &format!("--input subject=$(lfw run {workflow_id})"),
                ),
            ),
            (
                "missing continuation",
                source.replace(&format!("{command} \\"), &command),
            ),
            (
                "invalid JSON input",
                source.replace(subject, "--input subject='not-json'"),
            ),
        ] {
            assert!(
                !skill_has_documented_entrypoints(&invalid, workflow_id),
                "{workflow_id} accepted {case}"
            );
        }
        let warning = format!(
            "{source}\nDo not use `lfw run {workflow_id}` or `/workflows/{workflow_id}/run`.\n"
        );
        assert!(skill_has_documented_entrypoints(&warning, workflow_id));
        let ordinary_id = "lightflow.another_workflow";
        assert!(!skill_has_documented_entrypoints(
            &source.replace(workflow_id, ordinary_id),
            ordinary_id
        ));
    }
    Ok(())
}

#[test]
fn ordinary_skills_still_require_cli_and_http_examples() -> Result<(), Box<dyn std::error::Error>> {
    let source = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "projects/lightflow-std/workflows/text_plan/.agent/skills/lightflow-text-plan/SKILL.md",
    ))?;
    let workflow_id = "lightflow.text_plan";
    assert!(skill_has_documented_entrypoints(&source, workflow_id));
    for required in ["lfw run", "/workflows/lightflow.text_plan/run"] {
        assert!(!skill_has_documented_entrypoints(
            &source.replace(required, "missing entrypoint"),
            workflow_id
        ));
    }
    Ok(())
}

fn skill_has_frontmatter(source: &str) -> bool {
    let mut lines = source.lines();
    if lines.next() != Some("---") {
        return false;
    }
    let mut has_name = false;
    let mut has_description = false;
    let mut has_version = false;
    for line in lines {
        if line == "---" {
            return has_name && has_description && has_version;
        }
        has_name |= line.starts_with("name:");
        has_description |= line.starts_with("description:");
        has_version |= line.starts_with("version:");
    }
    false
}

fn collect_workflow_crates(
    root: &Path,
    current: &Path,
    crates: &mut Vec<PathBuf>,
) -> Result<(), Box<dyn std::error::Error>> {
    for entry in fs::read_dir(current)? {
        let entry = entry?;
        if entry.file_type()?.is_symlink() {
            continue;
        }
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let relative = path.strip_prefix(root)?;
        if relative
            .components()
            .any(|component| matches!(component.as_os_str().to_str(), Some("target" | "vendor")))
        {
            continue;
        }
        if path.join("Cargo.toml").exists()
            && path.join("src/lib.rs").exists()
            && relative
                .components()
                .any(|component| matches!(component.as_os_str().to_str(), Some("workflows")))
        {
            crates.push(path);
            continue;
        }
        collect_workflow_crates(root, &path, crates)?;
    }
    Ok(())
}

fn workflow_id_from_manifest(path: &Path) -> Result<String, Box<dyn std::error::Error>> {
    let manifest = fs::read_to_string(path)?.parse::<toml_edit::DocumentMut>()?;
    let package = manifest["package"]["name"]
        .as_str()
        .ok_or("workflow package name is missing")?;
    let suffix = package.strip_prefix("lightflow-").unwrap_or(package);
    Ok(format!("lightflow.{}", suffix.replace('-', "_")))
}
