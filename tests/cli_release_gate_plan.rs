#![allow(unused_imports)]

mod cli_project_support;
mod support;

use cli_project_support::*;
use lightflow::api::{ApiService, CheckProfile, ReleaseCheckOptions};
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::Command;
use support::*;

#[test]
fn lfw_release_check_reports_release_gates_without_running_them()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = tempfile::tempdir()?;
    let fixture_root = fixture.path().canonicalize()?;
    let root = fixture_root.as_path();
    prepare_release_gate_fixture(root)?;

    let before = lfw(root, ["release", "check"])?;
    assert_eq!(before["valid"], false, "release check report:\n{before:#?}");
    assert_eq!(before["failed"], 1, "release check report:\n{before:#?}");
    let replay_gate = before["checks"]
        .as_array()
        .expect("release checks")
        .iter()
        .find(|check| check["id"] == "release.review.selected_workflow_loop")
        .expect("selected workflow review");
    assert_eq!(replay_gate["status"], "failed", "{replay_gate:#?}");
    assert!(
        replay_gate["details"]
            .as_array()
            .expect("replay gate details")
            .iter()
            .any(|detail| detail
                .as_str()
                .is_some_and(|detail| detail.starts_with("loop.selected.replay.required:"))),
        "{replay_gate:#?}"
    );

    let run = lfw(
        root,
        [
            "run",
            "lightflow.text_plan",
            "-i",
            "value=\"release gate fixture\"",
        ],
    )?;
    let run_id = run["run_id"].as_str().expect("completed fixture run id");
    let trace = lfw(root, ["trace", run_id])?;
    assert_eq!(trace["manifest"]["status"], "completed", "{trace:#?}");
    assert_eq!(run["workflow_id"], "lightflow.text_plan");

    let report = lfw(root, ["release", "check"])?;
    assert_eq!(report["dry_run"], true);
    assert_eq!(report["workflow_id"], "lightflow.text_plan");
    assert_eq!(report["project_root"], root.display().to_string());

    let checks = report["checks"].as_array().expect("release checks");
    let passed = checks
        .iter()
        .filter(|check| check["status"] == "passed")
        .count();
    let warning_count = checks
        .iter()
        .filter(|check| check["status"] == "warning")
        .count();
    let failed = checks
        .iter()
        .filter(|check| check["status"] == "failed")
        .count();
    let planned = checks
        .iter()
        .filter(|check| check["status"] == "planned")
        .count();
    let skipped = checks
        .iter()
        .filter(|check| check["status"] == "skipped")
        .count();
    assert_eq!(report["passed"], passed);
    assert_eq!(report["warning_count"], warning_count);
    assert_eq!(report["failed"], failed);
    assert_eq!(report["planned"], planned);
    assert_eq!(report["skipped"], skipped);
    assert_eq!(report["valid"], true, "release check report:\n{report:#?}");
    assert_eq!(failed, 0);
    assert_eq!(report["failed"], 0);
    assert_eq!(report["issues"], serde_json::json!([]));
    assert!(
        checks
            .iter()
            .any(|check| check["id"] == "release.artifact.changelog"
                && check["status"] == "passed"
                && check["path"] == "CHANGELOG.md")
    );
    assert!(checks.iter().any(
        |check| check["id"] == "release.artifact.v0_2_checklist" && check["status"] == "passed"
    ));
    assert!(checks.iter().any(
        |check| check["id"] == "release.artifact.runtime_verification"
            && check["status"] == "passed"
    ));
    assert!(checks.iter().any(
        |check| check["id"] == "release.artifact.local_workflow_loop"
            && check["status"] == "passed"
    ));
    for id in [
        "release.document.changelog_cli",
        "release.document.changelog_api",
        "release.document.changelog_workflows",
        "release.document.changelog_runtime",
        "release.document.changelog_known_limitations",
        "release.document.changelog_migration_notes",
        "release.document.local_workflow_loop",
    ] {
        assert!(
            checks
                .iter()
                .any(|check| check["id"] == id && check["status"] == "passed"),
            "missing passed release document check {id}"
        );
    }
    assert!(checks.iter().any(|check| {
        check["id"] == "release.review.workflow_change_skills"
            && check["kind"] == "review"
            && matches!(check["status"].as_str(), Some("passed" | "warning"))
    }));
    assert!(checks.iter().any(|check| {
        check["id"] == "release.review.local_workflow_loop"
            && check["kind"] == "review"
            && matches!(check["status"].as_str(), Some("passed" | "warning"))
            && check["count"].as_u64().is_some()
    }));
    assert!(checks.iter().any(|check| {
        check["id"] == "release.review.local_workflow_loop"
            && check["details"].as_array().is_some_and(|details| {
                details.iter().any(|detail| {
                    detail
                        .as_str()
                        .unwrap_or_default()
                        .contains("loop.models.readiness")
                })
            })
    }));
    assert!(checks.iter().any(|check| {
        check["id"] == "release.review.selected_workflow_loop"
            && check["kind"] == "review"
            && check["status"] == "passed"
            && check["message"]
                .as_str()
                .is_some_and(|message| message.contains("lightflow.text_plan"))
    }));
    assert!(checks.iter().any(|check| {
        check["id"] == "release.review.project_workspaces"
            && check["kind"] == "review"
            && (check["status"] == "passed" || check["status"] == "warning")
            && check["path"] == "projects"
    }));
    assert!(checks.iter().any(|check| {
        check["id"] == "release.review.workflow_publish_ready"
            && check["kind"] == "review"
            && check["status"] == "passed"
            && check["count"].as_u64().is_some_and(|count| count > 0)
            && check["message"]
                .as_str()
                .is_some_and(|message| message.contains("workflow crate"))
    }));

    let planned_commands = checks
        .iter()
        .filter(|check| check["kind"] == "command")
        .map(|check| check["command"].clone())
        .collect::<Vec<_>>();
    assert_eq!(
        planned_commands,
        vec![
            serde_json::json!(["cargo", "fmt", "--check"]),
            serde_json::json!(["scripts/check-source-shape.sh"]),
            serde_json::json!(["cargo", "run", "--bin", "lfw", "--", "loop", "check"]),
            serde_json::json!([
                "cargo",
                "run",
                "--bin",
                "lfw",
                "--",
                "loop",
                "check",
                "lightflow.text_plan",
                "--require-replay"
            ]),
            serde_json::json!(["cargo", "run", "--bin", "lfw", "--", "loop", "changes"]),
            serde_json::json!(["cargo", "run", "--bin", "lfw", "--", "loop", "projects"]),
            serde_json::json!([
                "cargo", "run", "--bin", "lfw", "--", "loop", "projects", "--dirty"
            ]),
            serde_json::json!([
                "cargo",
                "run",
                "--bin",
                "lfw",
                "--",
                "publish",
                "--workflows",
                "--require-publishable"
            ]),
            serde_json::json!(["cargo", "clippy", "--all-targets", "--", "-D", "warnings"]),
            serde_json::json!(["cargo", "test"]),
            serde_json::json!([
                "cargo",
                "test",
                "--test",
                "standard_workflow_skills",
                "repository_workflow_crates_have_agent_skills"
            ]),
            serde_json::json!(["cargo", "test", "--features", "rig", "--test", "llm_rig"]),
            serde_json::json!(["cargo", "check", "--features", "flux-native"]),
        ]
    );
    assert!(checks.iter().any(|check| check["status"] == "planned"));
    Ok(())
}

#[test]
fn lfw_dev_check_reports_developer_gate_plan_without_running_commands()
-> Result<(), Box<dyn std::error::Error>> {
    let report = lfw(
        Path::new(env!("CARGO_MANIFEST_DIR")),
        ["dev", "check", "--workflow", "lightflow.text_to_image"],
    )?;
    assert_eq!(report["profile"], "development");
    assert_eq!(report["dry_run"], true);
    assert_eq!(report["workflow_id"], "lightflow.text_to_image");

    let checks = report["checks"].as_array().expect("dev checks");
    assert!(checks.iter().all(|check| check["kind"] != "artifact"));
    assert!(checks.iter().all(|check| check["kind"] != "document"));
    let local_loop_review = checks
        .iter()
        .find(|check| check["id"] == "release.review.local_workflow_loop")
        .expect("local loop review");
    let local_loop_details = local_loop_review["details"]
        .as_array()
        .expect("local loop review details");
    if local_loop_review["status"] == "failed" {
        assert!(
            local_loop_details.len() > 1,
            "local loop review details:\n{local_loop_details:#?}"
        );
        assert!(
            local_loop_details.iter().any(|detail| detail
                .as_str()
                .unwrap_or_default()
                .contains("HTTP `/workflows/")),
            "local loop review details:\n{local_loop_details:#?}"
        );
    }
    assert!(
        checks
            .iter()
            .any(|check| check["id"] == "release.command.fmt" && check["status"] == "planned")
    );
    assert!(
        checks
            .iter()
            .any(|check| check["id"] == "release.command.clippy" && check["status"] == "planned")
    );
    assert!(
        checks
            .iter()
            .any(|check| check["id"] == "release.command.test" && check["status"] == "planned")
    );
    Ok(())
}

fn prepare_release_gate_fixture(root: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR"));
    for relative in [
        ".gitignore",
        "CHANGELOG.md",
        "docs/v0.2-checklist.md",
        "docs/runtime-verification.md",
        "docs/local-workflow-loop.md",
    ] {
        let destination = root.join(relative);
        fs::create_dir_all(destination.parent().expect("fixture file parent"))?;
        fs::copy(repository.join(relative), destination)?;
    }

    let standard = repository.join("tests/fixtures/release_gate");
    fs::copy(standard.join("Cargo.toml"), root.join("Cargo.toml"))?;
    // Keep the real local text pipeline and a declared model warning, without running a model.
    for workflow in ["text_plan", "text_prompt", "text_result", "text_to_image"] {
        for relative in [
            "Cargo.toml".to_owned(),
            "src/lib.rs".to_owned(),
            format!(
                ".agent/skills/lightflow-{}/SKILL.md",
                workflow.replace('_', "-")
            ),
        ] {
            let path = Path::new("workflows").join(workflow).join(relative);
            let destination = root.join(&path);
            fs::create_dir_all(destination.parent().expect("workflow fixture parent"))?;
            fs::copy(standard.join(path), destination)?;
        }
    }

    git_ok(root, ["init"])?;
    git_ok(root, ["add", "."])?;
    git_ok(
        root,
        [
            "-c",
            "user.name=LightFlow Test",
            "-c",
            "user.email=lightflow@example.test",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "release gate fixture",
        ],
    )?;
    Ok(())
}
